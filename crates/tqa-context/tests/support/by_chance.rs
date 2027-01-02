//! Journals as the runtime writes them, played by chance, and how a cut one is held against the whole of it.
#![allow(dead_code, reason = "each file of tests takes what it needs")]
use proptest::prelude::*;
use serde_json::json;
use std::error::Error;
use tqa_context::{
    COMPACT_MIN_KEEP_TURNS, FIRST_MESSAGE_BYTES, choice_is_readable, first_message_filed,
    newest_first, plan_compaction_keeping, project_turn, resume_point, summarised_through,
};
use tqa_types::{
    BudgetKind, COMPACT_KEEP_TURNS, COMPACTION_VERSION, Capability, CompactionSource,
    DecisionChoice, DecisionPoint, ErrorCode, Event, FinishReason, HistoryHead, LeftOutPart,
    ReasoningItem, RunId, Seq, ServerFrame, ToolStatus, WireProtocol, WorkspaceCloneStatus,
};

pub type TestResult = Result<(), Box<dyn Error>>;
pub type Fallible<T> = Result<T, Box<dyn Error>>;

/// What a step does.
#[derive(Clone, Copy, Debug)]
pub enum Turn {
    Read,
    /// Two calls at once, with some words and a reasoning state before them.
    ReadTwo,
    /// Notes; whether they were written.
    Notes(bool),
    /// The model's first try broke off.
    Again,
    /// The same, with a call to write notes in it; the second try's call, to another tool, has the same name.
    Abandoned,
    /// The decision engine acts instead of the model.
    Acts,
    /// A read, and the loop's warning that nothing new comes.
    Warned,
    /// A read, after the run was resumed in a new runtime.
    Resumed,
    /// A read that waited for an approval, as journals from before 18.0 have it.
    Asked,
}
/// What the gateway or the supervisor journals before a run.
#[derive(Clone, Copy, Debug)]
pub enum Before {
    Nothing,
    Environment,
    SetUp,
}
/// How a run ends. `Cut`: with a call that nobody answered; the next run closes it first.
#[derive(Clone, Copy, Debug)]
pub enum End {
    Answered,
    Failed,
    Cut,
}
#[derive(Clone, Debug)]
pub struct Run {
    pub before: Before,
    /// Its message is longer than the longest that is never cut.
    pub long: bool,
    pub files: bool,
    /// Each step, and a summary before it that keeps so many turns.
    pub steps: Vec<(Option<usize>, Turn)>,
    /// The history file can't be written in this run, so its summaries file no first message.
    pub unfiled: bool,
    /// Before this step, a summary that ends where the last one ended, and whether it says that it filed the first message:
    /// 18.6.3 could journal one, and every reader passes it over (CTX-U-038).
    pub twin: Option<(usize, bool)>,
    pub end: End,
}

/// A journal as the runtime writes it, with the run and the step that each event belongs to.
#[derive(Default)]
pub struct Journal {
    pub frames: Vec<ServerFrame>,
    /// The call that the last run left open, with its step.
    pub open: Option<(RunId, u32, String)>,
    /// Before this step of the next run comes a choice that leaves out that run so far: no reader follows one inside a run.
    pub inside: Option<usize>,
}

impl Journal {
    pub fn next(&self) -> u64 {
        self.frames.len() as u64 + 1
    }
    pub fn add(&mut self, run: Option<&RunId>, step: Option<u32>, event: Event) {
        self.frames.push(ServerFrame::Event {
            seq: Seq::from(self.next()),
            run_id: run.cloned(),
            step,
            ts: "2026-12-26T00:00:00Z".into(),
            event,
        });
    }
    /// A person's message, and its text.
    pub fn message(&mut self, long: bool, files: bool) -> String {
        let number = self.next();
        let filler = if long { FIRST_MESSAGE_BYTES } else { 8 };
        let text = format!(
            "message {number} begins {} and ends {number}",
            "m".repeat(filler)
        );
        self.add(
            None,
            None,
            Event::MessageUser {
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: None,
                text: text.clone(),
                attachments: if files {
                    vec![format!("uploads/{number}.txt")]
                } else {
                    vec![]
                },
            },
        );
        text
    }
    pub fn result(&mut self, run: &RunId, step: u32, call: &str, status: ToolStatus) -> TestResult {
        let content = format!("result of {call} {}", "r".repeat(40));
        let event = Event::ToolResult {
            call_id: call.parse()?,
            status,
            content,
            target: None,
            evidence: None,
        };
        self.add(Some(run), Some(step), event);
        Ok(())
    }
    /// The summary that the loop would make now, when there is something to replace.
    pub fn summary(
        &mut self,
        run: &RunId,
        step: Option<u32>,
        (keep, unfiled): (usize, bool),
    ) -> Fallible<bool> {
        if !choice_is_readable(&self.frames)? {
            return Ok(false);
        }
        let Some(plan) = plan_compaction_keeping(&self.frames, keep)? else {
            return Ok(false);
        };
        let event = Event::Compaction {
            through_seq: plan.through_seq,
            source: CompactionSource::Fallback,
            version: COMPACTION_VERSION,
            first_message_filed: plan.files_first_message() && !unfiled,
            summary: plan.fallback,
        };
        self.add(Some(run), step, event);
        Ok(true)
    }
    /// Another summary with the last one's end; nothing when there is none yet.
    pub fn twin(&mut self, run: &RunId, step: Option<u32>, filed: bool) {
        let Some(through_seq) = summarised_through(&self.frames) else {
            return;
        };
        let event = Event::Compaction {
            through_seq,
            source: CompactionSource::Model,
            version: COMPACTION_VERSION,
            first_message_filed: filed,
            summary: tqa_types::CompactionSummary {
                goal: "what nobody may be told".into(),
                ..Default::default()
            },
        };
        self.add(Some(run), step, event);
    }
    /// The model's first try of a step, which breaks off; the attempt that counts.
    pub fn tried(&mut self, run: &RunId, number: u32, turn: Turn) -> Fallible<u32> {
        let at = Some(number);
        let started = |attempt| Event::StepStarted {
            step: number,
            attempt,
        };
        self.add(Some(run), at, started(1));
        if !matches!(turn, Turn::Again | Turn::Abandoned) {
            return Ok(1);
        }
        self.add(
            Some(run),
            at,
            Event::TextDelta {
                text: "half an ans".into(),
            },
        );
        if matches!(turn, Turn::Abandoned) {
            let call = Event::ToolCall {
                call_id: format!("{run}-{number}-1").parse()?,
                name: "write_notes".into(),
                arguments: json!({"text": "abandoned notes"}),
            };
            self.add(Some(run), at, call);
        }
        self.add(Some(run), at, started(2));
        Ok(2)
    }
    /// A step in which the engine runs one call; there is no answer of a model in it.
    pub fn acted(&mut self, run: &RunId, number: u32, answered: bool) -> TestResult {
        let (at, id) = (Some(number), format!("{run}-{number}-1"));
        let arguments = json!({"path": format!("{id}.md")});
        let decision = Event::Decision {
            point: DecisionPoint::BeforeStep,
            engine: "router".into(),
            choice: DecisionChoice::Act {
                tool: "read_file".into(),
                arguments: arguments.clone(),
            },
            latency_ms: 3,
        };
        self.add(Some(run), at, decision);
        self.add(
            Some(run),
            at,
            Event::StepStarted {
                step: number,
                attempt: 1,
            },
        );
        let call = Event::ToolCall {
            call_id: id.parse()?,
            name: "read_file".into(),
            arguments,
        };
        self.add(Some(run), at, call);
        self.add(
            Some(run),
            at,
            Event::ToolStart {
                call_id: id.parse()?,
            },
        );
        if !answered {
            self.open = Some((run.clone(), number, id));
            return Ok(());
        }
        self.result(run, number, &id, ToolStatus::Ok)?;
        self.add(
            Some(run),
            at,
            Event::StepCompleted {
                step: number,
                duration_ms: 1,
            },
        );
        Ok(())
    }
    /// What the model says before its calls: words and a reasoning state.
    pub fn thought(&mut self, run: &RunId, number: u32) -> TestResult {
        let text = format!("words of {run} {number}");
        self.add(Some(run), Some(number), Event::TextDelta { text });
        let item = json!({"type": "reasoning", "id": format!("{run}-{number}")}).to_string();
        let state = Event::ReasoningState {
            protocol: WireProtocol::OpenAiResponses,
            route: "route".into(),
            model: "model".into(),
            bytes: u32::try_from(item.len())?,
            item: Some(ReasoningItem::new(item)?),
        };
        self.add(Some(run), Some(number), state);
        Ok(())
    }
    /// The calls of the attempt that counts, its count and its end.
    pub fn asked(
        &mut self,
        run: &RunId,
        number: u32,
        turn: Turn,
        attempt: u32,
    ) -> Fallible<Vec<String>> {
        let at = Some(number);
        let calls = if matches!(turn, Turn::ReadTwo) { 2 } else { 1 };
        let ids: Vec<String> = (1..=calls).map(|n| format!("{run}-{number}-{n}")).collect();
        for id in &ids {
            let (name, arguments) = match turn {
                Turn::Notes(_) => ("write_notes", json!({"text": format!("notes by {id}")})),
                _ => ("read_file", json!({"path": format!("{id}.md")})),
            };
            let call = Event::ToolCall {
                call_id: id.parse()?,
                name: name.into(),
                arguments,
            };
            self.add(Some(run), at, call);
        }
        let usage = Event::Usage {
            prompt_tokens: if self.next().is_multiple_of(7) {
                0
            } else {
                100 + self.next()
            },
            completion_tokens: 5,
            cached_tokens: None,
            reasoning_tokens: None,
            estimated: false,
            estimated_input: Some(100),
            estimated_images: Some(self.next() % 2 * 50),
            estimated_route: Some(format!("route-{}", self.next() % 5 % 3)),
        };
        self.add(Some(run), at, usage);
        let finish_reason = FinishReason::ToolCalls;
        self.add(
            Some(run),
            at,
            Event::ModelCompleted {
                step: number,
                attempt,
                finish_reason,
            },
        );
        Ok(ids)
    }
    pub fn step(&mut self, run: &RunId, number: u32, turn: Turn, answered: bool) -> TestResult {
        if matches!(turn, Turn::Acts) {
            return self.acted(run, number, answered);
        }
        if matches!(turn, Turn::Resumed) {
            let resumed = Event::RunResumed {
                run_id: run.clone(),
                from_step: number,
            };
            self.add(Some(run), None, resumed);
        }
        let at = Some(number);
        let attempt = self.tried(run, number, turn)?;
        if matches!(turn, Turn::ReadTwo) {
            self.thought(run, number)?;
        }
        let ids = self.asked(run, number, turn, attempt)?;
        if matches!(turn, Turn::Asked) {
            let seq = Seq::from(self.next());
            self.frames.push(ServerFrame::PermissionRequest { seq });
        }
        for id in &ids {
            if !answered && Some(id) == ids.last() {
                self.open = Some((run.clone(), number, id.clone()));
                return Ok(());
            }
            let failed = matches!(turn, Turn::Notes(false));
            let status = if failed {
                ToolStatus::Error
            } else {
                ToolStatus::Ok
            };
            self.result(run, number, id, status)?;
        }
        self.add(
            Some(run),
            at,
            Event::StepCompleted {
                step: number,
                duration_ms: 1,
            },
        );
        if matches!(turn, Turn::Warned) {
            let warning = Event::BudgetWarning {
                budget: BudgetKind::NoProgress,
                used: 6,
                limit: 12,
            };
            self.add(Some(run), at, warning);
        }
        Ok(())
    }
    /// Answers the call that the last run left open.
    pub fn close(&mut self) -> TestResult {
        if let Some((run, step, call)) = self.open.take() {
            self.result(&run, step, &call, ToolStatus::Interrupted)?;
        }
        Ok(())
    }
    /// Plays a whole run; the sequence of its message.
    pub fn play(&mut self, shape: &Run) -> Fallible<Seq> {
        self.close()?;
        match shape.before {
            Before::Nothing => {}
            Before::Environment => {
                let version = self.next();
                let changed = Event::EnvironmentChanged {
                    template: "workstation".into(),
                    capabilities: vec![Capability::Shell],
                    version: Some(version),
                };
                self.add(None, None, changed);
            }
            Before::SetUp => {
                let done = Event::WorkspaceClone {
                    status: WorkspaceCloneStatus::Completed,
                    code: None,
                    message: "The repository is there".into(),
                };
                self.add(None, None, done);
            }
        }
        let begin = Seq::from(self.next());
        self.message(shape.long, shape.files);
        let run: RunId = format!("r-{begin}").parse()?;
        self.add(
            Some(&run),
            None,
            Event::RunStarted {
                run_id: run.clone(),
            },
        );
        let last = shape.steps.len();
        for (index, (summary, turn)) in shape.steps.iter().enumerate() {
            let number = u32::try_from(index)? + 1;
            if self.inside.take_if(|step| *step == index).is_some() {
                let through = Seq::from(self.next()).previous().ok_or("no event")?;
                let parts = vec![LeftOutPart {
                    from: begin,
                    through,
                }];
                self.add(None, None, Event::HistoryLeftOut { parts });
            }
            let behind = number.checked_sub(1).filter(|step| *step > 0);
            if let Some(keep) = summary {
                self.summary(&run, behind, (*keep, shape.unfiled))?;
            }
            if let Some((_, filed)) = shape.twin.filter(|(before, _)| *before == index + 1) {
                self.twin(&run, behind, filed);
            }
            let answered = index + 1 < last || !matches!(shape.end, End::Cut);
            self.step(&run, number, *turn, answered)?;
        }
        let end = match shape.end {
            End::Answered => Event::RunCompleted {
                run_id: run.clone(),
            },
            End::Failed | End::Cut => Event::RunFailed {
                provider_code: None,
                run_id: run.clone(),
                code: ErrorCode::Internal,
                reason: "stopped".into(),
                provider_message: None,
                too_long: None,
                failure: None,
            },
        };
        self.add(Some(&run), None, end);
        Ok(begin)
    }
}

/// `count` steps that read, the summaries at the places given.
pub fn reads(count: usize, summaries: &[(usize, usize)]) -> Vec<(Option<usize>, Turn)> {
    let keep = |step| {
        summaries
            .iter()
            .find(|(at, _)| *at == step)
            .map(|(_, keep)| *keep)
    };
    (1..=count).map(|step| (keep(step), Turn::Read)).collect()
}
pub fn plain(steps: Vec<(Option<usize>, Turn)>) -> Run {
    Run {
        before: Before::Nothing,
        long: false,
        files: false,
        steps,
        unfiled: false,
        twin: None,
        end: End::Answered,
    }
}
/// Plays the runs; the journal, and where each run's message stands.
pub fn played(runs: &[Run]) -> Fallible<(Vec<ServerFrame>, Vec<Seq>)> {
    let mut journal = Journal::default();
    let begins = runs
        .iter()
        .map(|run| journal.play(run))
        .collect::<Fallible<_>>()?;
    Ok((journal.frames, begins))
}

pub fn sequence(frame: &ServerFrame) -> Option<Seq> {
    match frame {
        ServerFrame::Event { seq, .. } => Some(*seq),
        _ => None,
    }
}
pub fn head(cut: &[ServerFrame]) -> Fallible<&HistoryHead> {
    match cut.first() {
        Some(ServerFrame::Event {
            event: Event::HistoryHead(head),
            ..
        }) => Ok(head),
        other => Err(format!("no head: {other:?}").into()),
    }
}
/// The newest event of `frames` for which `wanted` holds.
pub fn newest(frames: &[ServerFrame], wanted: impl Fn(&Event) -> bool) -> Option<&ServerFrame> {
    let holds =
        |frame: &&ServerFrame| matches!(frame, ServerFrame::Event { event, .. } if wanted(event));
    frames.iter().rev().find(holds)
}

/// What a request on `route` is measured by: its newest usable count, and when that had images the newest without any.
pub fn counts<'a>(
    newest_first: impl Iterator<Item = &'a ServerFrame>,
    route: &str,
) -> Vec<&'a ServerFrame> {
    let mut found = Vec::new();
    for frame in newest_first {
        let ServerFrame::Event {
            event:
                Event::Usage {
                    prompt_tokens,
                    estimated_input: Some(estimated),
                    estimated_images: Some(images),
                    estimated_route: Some(on),
                    ..
                },
            ..
        } = frame
        else {
            continue;
        };
        if on != route || *prompt_tokens == 0 || *estimated == 0 {
            continue;
        }
        if found.is_empty() || *images == 0 {
            found.push(frame);
        }
        if *images == 0 {
            break;
        }
    }
    found
}

/// Holds `cut` against `whole`, of which it is a cut. Every way in which the runtime looks at a history is asked of both.
pub fn same(cut: &[ServerFrame], whole: &[ServerFrame]) -> Result<(), String> {
    let equal = |what: &str, holds: bool| {
        if holds {
            Ok(())
        } else {
            Err(format!("{what} differs"))
        }
    };
    let kept = cut.len() - 1;
    equal(
        "what stands from the beginning on",
        cut[1..] == whole[whole.len() - kept..],
    )?;
    let head = head(cut).map_err(|error| error.to_string())?;
    let first = cut.get(1).and_then(sequence);
    equal("the head's beginning", Some(head.begin) == first)?;
    equal(
        "the head's place",
        cut.first().and_then(sequence).and_then(Seq::next) == first,
    )?;
    equal(
        "the head's summary",
        Some(head.summary) == summarised_through(whole),
    )?;
    equal(
        "what the model gets",
        project_turn(cut) == project_turn(whole),
    )?;
    equal(
        "where the task goes on",
        resume_point(cut) == resume_point(whole),
    )?;
    for keep in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
        let plans = [cut, whole].map(|frames| plan_compaction_keeping(frames, keep));
        equal(
            &format!("the next summary, keeping {keep},"),
            plans[0] == plans[1],
        )?;
    }
    equal(
        "whether the first message is filed",
        first_message_filed(cut) == first_message_filed(whole),
    )?;
    // What is read by its kind alone: behind the beginning, or in the head.
    let environment = |event: &Event| matches!(event, Event::EnvironmentChanged { .. });
    let set_up = |event: &Event| matches!(event, Event::WorkspaceClone { .. });
    for route in ["route-0", "route-1", "route-2"] {
        equal(
            &format!("what was counted on {route}"),
            counts(newest_first(cut), route) == counts(whole.iter().rev(), route),
        )?;
    }
    for (what, found, wanted) in [
        (
            "the last environment",
            newest(&cut[1..], environment).or(head.environment.as_deref()),
            newest(whole, environment),
        ),
        (
            "the project's set-up",
            newest(&cut[1..], set_up).or(head.set_up.as_deref()),
            newest(whole, set_up),
        ),
    ] {
        equal(what, found == wanted)?;
    }
    Ok(())
}

pub fn any_turn() -> impl Strategy<Value = Turn> {
    prop_oneof![
        6 => Just(Turn::Read),
        2 => Just(Turn::ReadTwo),
        1 => any::<bool>().prop_map(Turn::Notes),
        1 => Just(Turn::Again),
        1 => Just(Turn::Abandoned),
        1 => Just(Turn::Acts),
        1 => Just(Turn::Warned),
        1 => Just(Turn::Resumed),
        1 => Just(Turn::Asked),
    ]
}
pub fn any_run() -> impl Strategy<Value = Run> {
    let keep = COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS;
    let step = (prop::option::weighted(0.12, keep), any_turn());
    let before = prop_oneof![4 => Just(Before::Nothing), 1 => Just(Before::Environment), 1 => Just(Before::SetUp)];
    let end = prop_oneof![5 => Just(End::Answered), 1 => Just(End::Failed), 1 => Just(End::Cut)];
    (
        before,
        prop::bool::weighted(0.2),
        prop::bool::weighted(0.2),
        prop::collection::vec(step, 0..14),
        prop::bool::weighted(0.2),
        prop::option::weighted(0.2, (1_usize..14, any::<bool>())),
        end,
    )
        .prop_map(|(before, long, files, steps, unfiled, twin, end)| Run {
            before,
            long,
            files,
            steps,
            unfiled,
            twin,
            end,
        })
}
