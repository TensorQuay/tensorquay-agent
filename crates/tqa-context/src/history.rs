//! Shared pure history validation for message projection and recovery decisions.
mod compaction;
mod left_out;
mod nearly_up;
mod phases;
mod shown;
mod state;
use crate::{Message, ProjectionError, ReasoningStateRecord, Role};
pub(crate) use state::{Attempt, Call, Compacted, Entry, Run, Step};
use tqa_types::{
    BudgetKind, Event, HistoryHead, LeftOutPart, OpenCall, PutAway, RunId, Seq, ServerFrame,
    ToolCallId, ToolStatus, validate_attachments,
};

/// The builtin whose successful calls set the run notes.
pub(crate) const WRITE_NOTES: &str = "write_notes";
/// A `provider.retry` reason with this prefix records an unreadable text-protocol reply (ADR-0007).
pub const FALLBACK_RETRY_PREFIX: &str = "fallback_parse: ";
/// The `provider.retry` reason of an empty answer, which the next try is told of (CTX-U-046).
pub const EMPTY_RETRY: &str = "empty_response";
/// Where the sandbox mounts the workspace that upload paths are relative to.
const WORKSPACE_ROOT: &str = "/workspace";
const NO_PROGRESS_NUDGE: &str = "Recent steps repeated earlier tool results. Try a different approach, or explain why you cannot make progress.";

pub(crate) struct History {
    pub(crate) entries: Vec<Entry>,
    /// For each entry: the sequence that started it and the last sequence before it.
    pub(crate) starts: Vec<(Seq, Seq)>,
    pub(crate) steps: Vec<Step>,
    pub(crate) active: Option<RunId>,
    pub(crate) last_seq: Seq,
    /// The summary that counts: of those made from exactly what is in now, the one that reaches furthest.
    pub(crate) compacted: Option<Compacted>,
    /// What the person left out, by their last choice (ADR-0048).
    pub(crate) left_out: Vec<LeftOutPart>,
    /// Why that choice can't be read, when this history doesn't bear it out.
    unreadable: Option<ProjectionError>,
    /// Every run and every summary so far, in order.
    pub(crate) runs: Vec<Run>,
    /// Every choice so far, with its event's sequence.
    pub(crate) choices: Vec<(Seq, Vec<LeftOutPart>)>,
    pub(crate) summaries: Vec<Compacted>,
    /// Attachment paths of user entries that have any, keyed by entry index.
    pub(crate) attachments: std::collections::BTreeMap<usize, Vec<String>>,
    /// The user entries whose pictures and sounds went to the model with them, as far as the journal proves it.
    pub(crate) shown: shown::Shown,
    /// That a run's time is nearly up, as the last one was told.
    nearly_up: Option<nearly_up::NearlyUp>,
    /// A summary that counts has filed the long first message whole, so it is shown cut (CORE-E-047).
    pub(crate) first_message_filed: bool,
    /// What a cut history's head says: that one from before the beginning did, and that the first message's run has ended.
    filed_before: bool,
    ended_before: bool,
    /// The head of a history that is cut at a summary (CTX-U-035), and what stays of each part put away.
    pub(crate) head: Option<Box<HistoryHead>>,
    pub(crate) put_away: Vec<PutAway>,
    /// The calls in those that still wait for their results.
    pub(crate) open: Vec<OpenCall>,
    /// The last event whose streamed text and results aren't copied: a summary has replaced them, and nothing shows them again.
    without_text: Seq,
    previous_seq: Seq,
    current: Option<usize>,
    /// The run and step of a journaled engine action whose step hasn't started yet.
    pending_act: Option<(RunId, u32)>,
}
#[derive(Clone, Copy)]
pub(super) struct Envelope<'a> {
    seq: Seq,
    run: Option<&'a RunId>,
    step: Option<u32>,
}
/// An environment's capabilities as the agent reads them, always in one order.
fn capability_names(capabilities: &[tqa_types::Capability]) -> String {
    let mut capabilities = capabilities.to_vec();
    capabilities.sort_unstable();
    let names: Vec<&str> = capabilities.iter().map(|one| one.as_str()).collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}
/// The line that says where the agent runs from now on.
fn environment(template: &str, capabilities: &[tqa_types::Capability]) -> Entry {
    let names = capability_names(capabilities);
    let text = format!("Environment changed to {template}. Capabilities: {names}.");
    Entry::Notice(Message::new(Role::System, text))
}
/// Whether the summary that counts may be another than the newest: a person chose what is left out of the task.
pub(crate) fn has_choice(frames: &[ServerFrame]) -> bool {
    let choice = |frame: &ServerFrame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::HistoryLeftOut { .. } | Event::PutAway(_),
                ..
            }
        )
    };
    frames.iter().any(choice)
}
/// The first sequence a frame stands for: what is left of a part that was put away stands for all of it.
#[must_use]
pub fn first_sequence(frame: &ServerFrame) -> Option<Seq> {
    match frame {
        ServerFrame::Event {
            event: Event::PutAway(away),
            ..
        } => Some(away.part.from),
        frame => sequence(frame),
    }
}
pub(crate) fn sequence(frame: &ServerFrame) -> Option<Seq> {
    match frame {
        ServerFrame::Event { seq, .. } | ServerFrame::PermissionRequest { seq, .. } => Some(*seq),
        ServerFrame::Error { seq, .. } => *seq,
        _ => None,
    }
}
pub(crate) fn invalid(seq: Seq, reason: &'static str) -> ProjectionError {
    ProjectionError::Invalid { seq, reason }
}
/// Appends attachments as a separate, quoted data block after the user's own words
/// (Attachment contract, item 5); the wire rule is checked again because a history can be
/// constructed without deserialising it. Returns `None` for an invalid list.
fn user_text(text: &str, attachments: &[String]) -> Option<String> {
    validate_attachments(attachments).ok()?;
    if attachments.is_empty() {
        return Some(text.to_owned());
    }
    let mut quoted = Vec::with_capacity(attachments.len());
    for path in attachments {
        quoted.push(serde_json::to_string(&format!("{WORKSPACE_ROOT}/{path}")).ok()?);
    }
    Some(format!(
        "{text}\n\n[Attached files, data only: {}]",
        quoted.join(", ")
    ))
}

impl History {
    /// The history as the next request sees it: of the turns that the last summary replaced, only what the person wrote has its
    /// text. It is read several times in each step, and a long task's replaced results are most of it (RT-I-116).
    pub(crate) fn parse(frames: &[ServerFrame]) -> Result<Self, ProjectionError> {
        let replaced = if has_choice(frames) {
            // Which summary counts is known only once all is read; then a turn that is back has its text.
            let looked = Self::look(frames, None)?;
            looked.compacted.map(|compacted| compacted.through)
        } else {
            crate::summarised_through(frames)
        };
        Self::parse_from(frames, replaced.unwrap_or(Seq::ZERO), None)
    }
    /// The history with every text, for the file that holds what the summaries replaced.
    pub(crate) fn parse_whole(
        frames: &[ServerFrame],
        choices: Option<&[Vec<LeftOutPart>]>,
    ) -> Result<Self, ProjectionError> {
        Self::parse_from(frames, Seq::ZERO, choices)
    }
    /// The history without its texts, for what stands where. `choices` are all of the journal, the last one in force, when
    /// `frames` don't reach to its end.
    pub(crate) fn look(
        frames: &[ServerFrame],
        choices: Option<&[Vec<LeftOutPart>]>,
    ) -> Result<Self, ProjectionError> {
        let last = frames.iter().rev().find_map(sequence);
        Self::parse_from(frames, last.unwrap_or(Seq::ZERO), choices)
    }
    fn parse_from(
        frames: &[ServerFrame],
        without_text: Seq,
        choices: Option<&[Vec<LeftOutPart>]>,
    ) -> Result<Self, ProjectionError> {
        let mut history = Self {
            without_text,
            entries: Vec::new(),
            starts: Vec::new(),
            steps: Vec::new(),
            active: None,
            last_seq: Seq::ZERO,
            compacted: None,
            left_out: Vec::new(),
            unreadable: None,
            runs: Vec::new(),
            choices: Vec::new(),
            summaries: Vec::new(),
            attachments: std::collections::BTreeMap::new(),
            shown: shown::Shown::default(),
            nearly_up: None,
            first_message_filed: false,
            filed_before: false,
            ended_before: false,
            head: None,
            put_away: Vec::new(),
            open: Vec::new(),
            pending_act: None,
            previous_seq: Seq::ZERO,
            current: None,
        };
        for frame in frames {
            let seq = match frame {
                ServerFrame::Event { seq, .. }
                | ServerFrame::PermissionRequest { seq, .. }
                | ServerFrame::Error { seq: Some(seq), .. } => *seq,
                _ => continue,
            };
            // What stands for a part has its last sequence, and follows what came before its first.
            let first = first_sequence(frame).unwrap_or(seq);
            if seq == Seq::ZERO
                || (history.last_seq != Seq::ZERO && history.last_seq.next() != Some(first))
            {
                return Err(invalid(seq, "sequences must be contiguous"));
            }
            history.previous_seq = history.last_seq;
            history.last_seq = seq;
            if let ServerFrame::Event {
                event,
                run_id,
                step,
                ..
            } = frame
            {
                history.apply(
                    event,
                    Envelope {
                        seq,
                        run: run_id.as_ref(),
                        step: *step,
                    },
                )?;
            }
        }
        history.settle(choices);
        Ok(history)
    }
    fn apply(&mut self, event: &Event, envelope: Envelope<'_>) -> Result<(), ProjectionError> {
        match event {
            Event::EnvironmentChanged {
                template,
                capabilities,
                ..
            } => {
                self.push_entry(environment(template, capabilities), envelope.seq);
            }
            Event::MessageUser {
                text, attachments, ..
            } => self.user(text, attachments, envelope)?,
            Event::HistoryHead(head) => self.headed(head, envelope)?,
            Event::PutAway(away) => self.passed(away, envelope)?,
            Event::RunStarted { run_id } => self.start_run(run_id, envelope)?,
            Event::RunCompleted { run_id }
            | Event::RunCancelled { run_id, .. }
            | Event::RunFailed { run_id, .. } => self.end_run(run_id, event, envelope)?,
            Event::HistoryLeftOut { parts } => self.choose(parts, envelope),
            Event::StepStarted { step, attempt } => self.begin_step(*step, *attempt, envelope)?,
            Event::ModelCompleted { step, attempt, .. } => {
                self.finish_model(*step, *attempt, envelope)?;
            }
            Event::StepCompleted { step, .. } => self.finish_step(*step, envelope)?,
            Event::BudgetWarning {
                budget,
                used,
                limit,
            } => self.warned(*budget, *used, *limit, envelope)?,
            Event::ProviderRetry {
                reason,
                fallback_problem,
                ..
            } => {
                if let Some(code) = reason.strip_prefix(FALLBACK_RETRY_PREFIX) {
                    self.active_step(envelope)?.nudge =
                        Some((code.to_owned(), fallback_problem.clone()));
                } else if reason == EMPTY_RETRY {
                    self.active_step(envelope)?.nudge = Some((reason.clone(), None));
                }
            }
            Event::TextDelta { .. }
            | Event::ReasoningDelta { .. }
            | Event::ReasoningState { .. } => {
                self.streamed(event, envelope)?;
            }
            Event::ToolCall {
                call_id,
                name,
                arguments,
            } => self.add_call(call_id, name, arguments, envelope)?,
            Event::ToolStart { call_id } => self.start_call(call_id, envelope)?,
            Event::ToolResult {
                call_id,
                content,
                status,
                ..
            } => {
                self.shown.has_result();
                self.result(call_id, content, *status != ToolStatus::Ok, envelope)?;
            }
            Event::Usage {
                estimated_images: Some(1..),
                ..
            } => self.carried_media(),
            Event::Compaction {
                through_seq,
                summary,
                first_message_filed,
                ..
            } => self.compact(*through_seq, summary, *first_message_filed, envelope)?,
            // The engine acts in the step this decision is journaled with, which starts next.
            Event::Decision {
                point: tqa_types::DecisionPoint::BeforeStep,
                choice: tqa_types::DecisionChoice::Act { .. },
                ..
            } => {
                self.pending_act = envelope.run.cloned().zip(envelope.step);
            }
            _ => {}
        }
        Ok(())
    }
    /// The agent reads of two limits only; the other warnings are the page's.
    fn warned(
        &mut self,
        budget: BudgetKind,
        used: u64,
        limit: u64,
        envelope: Envelope<'_>,
    ) -> Result<(), ProjectionError> {
        match budget {
            BudgetKind::NoProgress => self.progress_warning(envelope)?,
            BudgetKind::WallClock => self.time_nearly_up(used, limit, envelope),
            _ => {}
        }
        Ok(())
    }
    /// The head of a cut history: the first message that is in, and what became of what lay before the beginning.
    fn headed(
        &mut self,
        head: &HistoryHead,
        envelope: Envelope<'_>,
    ) -> Result<(), ProjectionError> {
        if !self.entries.is_empty() || envelope.seq.next() != Some(head.begin) {
            return Err(invalid(
                envelope.seq,
                "a head that isn't before the beginning",
            ));
        }
        match &head.first_message {
            Some(ServerFrame::Event {
                seq,
                event:
                    Event::MessageUser {
                        text, attachments, ..
                    },
                ..
            }) => {
                let first = Envelope {
                    seq: *seq,
                    run: None,
                    step: None,
                };
                self.user(text, attachments, first)?;
            }
            None => {}
            Some(_) => return Err(invalid(envelope.seq, "a head whose first message is none")),
        }
        // The first message's own run is long over: the beginning is another's.
        self.ended_before = head.first_message.is_some();
        self.filed_before = head.first_message_filed;
        self.chosen_before(head.chosen.as_ref());
        self.head = Some(Box::new(head.clone()));
        Ok(())
    }
    /// The last choice made in what isn't here.
    fn chosen_before(&mut self, chosen: Option<&(Seq, Vec<LeftOutPart>)>) {
        if let Some(chosen) = chosen {
            self.left_out.clone_from(&chosen.1);
            self.choices.push(chosen.clone());
        }
    }
    /// What stands for a part that the person left out: the environments in it stay known.
    fn passed(&mut self, away: &PutAway, envelope: Envelope<'_>) -> Result<(), ProjectionError> {
        if self.active.is_some() || away.part.through != envelope.seq {
            return Err(invalid(
                envelope.seq,
                "a part put away where it doesn't lie",
            ));
        }
        for frame in &away.environments {
            let ServerFrame::Event {
                seq,
                event:
                    Event::EnvironmentChanged {
                        template,
                        capabilities,
                        ..
                    },
                ..
            } = frame
            else {
                return Err(invalid(envelope.seq, "a part put away with another event"));
            };
            self.entries.push(environment(template, capabilities));
            self.starts
                .push((*seq, seq.previous().unwrap_or(Seq::ZERO)));
        }
        for inside in &away.summaries {
            let ServerFrame::Event {
                seq,
                event:
                    Event::Compaction {
                        through_seq,
                        summary,
                        first_message_filed,
                        ..
                    },
                ..
            } = &inside.event
            else {
                return Err(invalid(envelope.seq, "a part put away with another event"));
            };
            self.summaries.push(Compacted {
                seq: *seq,
                through: *through_seq,
                summary: summary.clone(),
                current_user: None,
                first_message_filed: *first_message_filed,
                left_out: inside.left_out.clone(),
            });
        }
        self.chosen_before(away.chosen.as_ref());
        self.open.extend_from_slice(&away.open);
        self.put_away.push(away.clone());
        Ok(())
    }
    /// A no-progress warning inside its run adds the fixed nudge as a notice.
    fn progress_warning(&mut self, envelope: Envelope<'_>) -> Result<(), ProjectionError> {
        if self.active.is_none() || self.active.as_ref() != envelope.run {
            return Err(invalid(
                envelope.seq,
                "progress warning outside its active run",
            ));
        }
        self.push_entry(
            Entry::Notice(Message::new(Role::User, NO_PROGRESS_NUDGE)),
            envelope.seq,
        );
        Ok(())
    }
    /// Text, reasoning text and opaque reasoning states belong to the attempt being streamed (ADR-0027).
    fn streamed(&mut self, event: &Event, envelope: Envelope<'_>) -> Result<(), ProjectionError> {
        let replaced = envelope.seq <= self.without_text;
        let attempt = self.streaming(envelope)?;
        if replaced {
            return Ok(());
        }
        match event {
            Event::TextDelta { text } => attempt.text.push_str(text),
            Event::ReasoningDelta { text } => attempt.reasoning.push_str(text),
            Event::ReasoningState {
                protocol,
                route,
                model,
                item,
                ..
            } => attempt.states.push(ReasoningStateRecord {
                protocol: *protocol,
                route: route.clone(),
                model: model.clone(),
                item: item.as_ref().map(|item| item.as_str().to_owned()),
            }),
            _ => {}
        }
        Ok(())
    }
    /// A user turn: its text (an agent team member's first turn already holds the lead's brief in its block) and its
    /// attachments.
    fn user(
        &mut self,
        text: &str,
        attachments: &[String],
        envelope: Envelope<'_>,
    ) -> Result<(), ProjectionError> {
        let text = user_text(text, attachments)
            .ok_or_else(|| invalid(envelope.seq, "invalid attachment references"))?;
        if !attachments.is_empty() {
            self.attachments
                .insert(self.entries.len(), attachments.to_vec());
        }
        self.push_entry(Entry::User(Message::new(Role::User, text)), envelope.seq);
        Ok(())
    }

    fn push_entry(&mut self, entry: Entry, seq: Seq) {
        self.entries.push(entry);
        self.starts.push((seq, self.previous_seq));
    }
    fn start_run(&mut self, run: &RunId, envelope: Envelope<'_>) -> Result<(), ProjectionError> {
        if self.active.is_some()
            || envelope.run.is_some_and(|header| header != run)
            || self.steps.iter().any(|step| &step.run_id == run)
        {
            return Err(invalid(envelope.seq, "invalid run start"));
        }
        if !self.dangling().is_empty() {
            return Err(invalid(envelope.seq, "ended run has unanswered calls"));
        }
        // A run begins with the message it answers.
        let begin = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::User(_)))
            .map_or(envelope.seq, |index| self.starts[index].0);
        self.runs.push(Run {
            id: run.clone(),
            started: envelope.seq,
            begin,
            end: None,
            failure: None,
        });
        self.active = Some(run.clone());
        self.shown.run_starts();
        self.current = None;
        Ok(())
    }
    fn end_run(
        &mut self,
        run: &RunId,
        event: &Event,
        envelope: Envelope<'_>,
    ) -> Result<(), ProjectionError> {
        if self.active.as_ref() != Some(run) || envelope.run.is_some_and(|header| header != run) {
            return Err(invalid(envelope.seq, "invalid run end"));
        }
        self.active = None;
        if let Some(last) = self.runs.last_mut() {
            last.end = Some(envelope.seq);
            if let Event::RunFailed { failure, .. } = event {
                last.failure = *failure;
            }
        }
        for step in self.steps.iter_mut().filter(|step| &step.run_id == run) {
            step.ended = true;
        }
        Ok(())
    }
    pub(crate) fn dangling(&self) -> Vec<ToolCallId> {
        let steps = self.steps.iter().filter(|step| step.ended);
        let open = self.open.iter().map(|open| open.call_id.clone());
        open.chain(steps.flat_map(Step::dangling)).collect()
    }
    fn active_step(&mut self, envelope: Envelope<'_>) -> Result<&mut Step, ProjectionError> {
        let index = self
            .current
            .ok_or_else(|| invalid(envelope.seq, "event outside a step"))?;
        let step = &mut self.steps[index];
        if self.active.as_ref() != Some(&step.run_id)
            || envelope.run != Some(&step.run_id)
            || envelope.step != Some(step.number)
            || step.completed
        {
            return Err(invalid(envelope.seq, "event outside its active step"));
        }
        step.last_seq = envelope.seq;
        Ok(step)
    }
    fn streaming(&mut self, envelope: Envelope<'_>) -> Result<&mut Attempt, ProjectionError> {
        let attempt = self
            .active_step(envelope)?
            .attempts
            .last_mut()
            .ok_or_else(|| invalid(envelope.seq, "missing attempt"))?;
        if attempt.complete {
            return Err(invalid(envelope.seq, "model response already complete"));
        }
        Ok(attempt)
    }
}
