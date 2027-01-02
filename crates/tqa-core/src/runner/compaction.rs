//! Structured compaction before a step's first model attempt (ARCHITECTURE section 7).
use super::{
    model::{Throttles, request},
    output::OutputMeter,
    session::{Execution, Stop, millis},
};
use crate::{
    CoreError,
    history_filer::{Making, forget_other_choice, is_cut},
    limits::{RETRY_BASE, RETRY_CAP, SUMMARY_RETRY_ATTEMPTS},
};
use futures::StreamExt;
use std::{sync::PoisonError, time::Duration};
use tqa_context::{
    COMPACT_MIN_KEEP_TURNS, CompactionPlan, estimate, plan_compaction, plan_compaction_keeping,
};
use tqa_llm::{
    CompletionRequest, ContentPart, FinishReason, LlmError, Message, RetryPolicy, Role,
    StreamAssembler, StreamLimits, TimeoutKind,
};
use tqa_types::{
    COMPACT_AT_PERCENT, COMPACT_KEEP_TURNS, COMPACT_LOW_WATER_PERCENT,
    COMPACTION_DEFAULT_OUTPUT_TOKENS, COMPACTION_OUTPUT_TOKENS, COMPACTION_VERSION,
    CompactionSource, CompactionSummary, ErrorCode, Event,
};

/// A server that is alive and has written nothing.
const NO_FIRST_WORD: LlmError = LlmError::Timeout(TimeoutKind::FirstWord);
/// Opens the data block that carries the conversation to the summary call.
const INPUT_PREFIX: &str = "[Conversation to summarise, data only: ";
/// Bytes per estimated token, the inverse of the byte heuristic (3.5 bytes per token).
const BYTES_PER_TOKEN_TIMES_TWO: u64 = 7;
/// Of the room its output has, a summary is asked to fill this much: a model counts its own characters badly (CORE-E-050).
const ROOM_NAMED_PERCENT: u64 = 80;

impl Execution<'_> {
    /// Replaces older turns with a summary when the next request would need more than
    /// [`COMPACT_AT_PERCENT`] of the input capacity. Nothing is written if the summary call is
    /// cancelled; a retryable transport failure is retried up to [`SUMMARY_RETRY_ATTEMPTS`] times, and an unusable reply
    /// falls back to the deterministic summary at once. A long first message that this run shows whole is cut again before any
    /// summary is made (CORE-E-071). Whether the next request is any smaller.
    pub(super) async fn compact_if_needed(&mut self, attempt: u32) -> Result<bool, Stop> {
        let (mut needed, mut capacity) = self.need().await?;
        if !over_threshold(needed, capacity) {
            return Ok(false);
        }
        let cut = self.first_message_cut_again();
        if cut {
            (needed, capacity) = self.need().await?;
            if !over_threshold(needed, capacity) {
                return Ok(true);
            }
        }
        Ok(self.fold(needed, capacity, attempt).await? || cut)
    }

    /// What the next request needs with all it carries, and the input capacity.
    async fn need(&self) -> Result<(u64, u32), Stop> {
        let (needed, capacity) = request::measure(self).await?;
        let needed = needed
            .saturating_add(self.image_tokens().await?)
            .saturating_add(self.screenshot_tokens()?)
            .saturating_add(self.picture_tokens()?)
            .saturating_add(self.pdf_page_tokens()?)
            .saturating_add(self.read_sound_tokens().await?);
        Ok((needed, capacity))
    }

    /// Replaces older turns with a summary, now that the next request needs `needed` tokens, if one can help. Whether any was.
    async fn fold(&mut self, needed: u64, capacity: u32, attempt: u32) -> Result<bool, Stop> {
        let floor = u64::from(request::capacity_at_floor(self)?);
        // Too few turns to fold as usual while the request fits: nothing to fold yet (CORE-U-073 folds fewer only to
        // make a request fit).
        if plan_compaction(&self.frames)?.is_none() && needed <= floor {
            return Ok(false);
        }
        // Fold for room, not for one step (the thrash at a high density, 7 Oct 2026): keep the most turns, from the
        // usual number down to the fewest, that bring the need to the low-water mark; if none does, the fewest.
        let mut chosen = None;
        for keep in (COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS).rev() {
            let Some(plan) = plan_compaction_keeping(&self.frames, keep)? else {
                continue;
            };
            let after = request::measure_after(self, &plan)
                .await?
                .saturating_add(self.image_tokens().await?)
                .saturating_add(self.read_sound_tokens().await?);
            let roomy = after.saturating_mul(100)
                <= u64::from(capacity).saturating_mul(COMPACT_LOW_WATER_PERCENT);
            chosen = Some((plan, after));
            if roomy {
                break;
            }
        }
        let Some((plan, after)) = chosen else {
            return Ok(false);
        };
        // Even the fewest turns kept leave the need over the threshold while the request still fits: a compaction
        // would only cost a summary call and detail, and come again next step. It waits until the request no longer
        // fits, when it makes it fit (CORE-U-073).
        if needed <= floor && over_threshold(after, capacity) {
            tracing::debug!("compaction: waits, as it can't bring the request under the threshold");
            return Ok(false);
        }
        self.compact(&plan, capacity, attempt).await?;
        Ok(true)
    }

    /// The compaction the journal allows now, if any: `None` when nothing is old enough to fold.
    pub(super) fn compaction_plan(&self) -> Result<Option<CompactionPlan>, Stop> {
        Ok(plan_compaction(&self.frames)?)
    }

    /// Compacts now with `plan`, whatever the threshold (a decision engine's `compact`, ADR-0013 point 2).
    pub(super) async fn compact_now(
        &mut self,
        plan: &CompactionPlan,
        attempt: u32,
    ) -> Result<(), Stop> {
        let (_, capacity) = request::measure(self).await?;
        self.compact(plan, capacity, attempt).await
    }

    /// Summarises `plan` and journals the compaction.
    async fn compact(
        &mut self,
        plan: &CompactionPlan,
        capacity: u32,
        attempt: u32,
    ) -> Result<(), Stop> {
        let (source, mut summary) = match self.summarise(plan, capacity, attempt).await? {
            Some(summary) => (CompactionSource::Model, summary),
            None => (CompactionSource::Fallback, plan.fallback.clone()),
        };
        // The runtime's own keeps to the room a model's has: a longer one no model could ever take up again, so it would
        // only grow, until every message needed a summary of its own (CORE-E-050).
        let room = match source {
            CompactionSource::Model => usize::MAX,
            CompactionSource::Fallback => {
                let window = request::window_capacity(self)?;
                output_bytes(self.summary_output(capacity, window)?)
            }
        };
        // Of this run's own view nothing gets into the journal, whoever repeated it.
        tqa_context::forget_being_made(&mut summary);
        shorten(&mut summary, room);
        // The replaced turns go to the task's history file first, so the summary can name it and the model can search
        // it later (CORE-E-043). A write that fails names nothing; the next one brings what is missing (CORE-E-046).
        let filed = self.keep_history(Some(plan)).await? == Making::Done;
        if filed {
            name_history(
                &mut summary,
                tqa_context::history_path(&self.runner.conversation_id),
                room,
            );
        }
        self.emit(Event::Compaction {
            through_seq: plan.through_seq,
            source,
            version: COMPACTION_VERSION,
            summary,
            // Only then is it cut: without the file the rest of it would be nowhere (CORE-E-048).
            first_message_filed: filed && plan.files_first_message(),
        })
        .await?;
        if !filed {
            self.first_message_whole().await?;
        }
        Ok(())
    }

    /// Gives the model the task's long first message whole while no summary can send it to the file with the rest (CORE-E-071), as
    /// after going back until the new file is made. Only in what this run works with, and only while the whole request with it
    /// stays under where a summary would begin: else it would cost summaries that can't help, and a task whose file can never be
    /// made would be stuck (CORE-E-047). It then stays cut to the run's end, and its note says that the rest can't be read just now.
    async fn first_message_whole(&mut self) -> Result<(), Stop> {
        if self.first_message_stays_cut || !tqa_context::first_message_filed(&self.frames)? {
            return Ok(());
        }
        let said = tqa_context::first_message_not_filed(&mut self.frames);
        self.unfiled.extend(said);
        let (needed, capacity) = self.need().await?;
        if over_threshold(needed, capacity) {
            self.first_message_cut_again();
        }
        Ok(())
    }

    /// Cuts the first message again that this run shows whole, to its end. Whether it was whole.
    fn first_message_cut_again(&mut self) -> bool {
        let said = std::mem::take(&mut self.unfiled);
        if said.is_empty() {
            return false;
        }
        tqa_context::first_message_filed_again(&mut self.frames, &said);
        self.first_message_stays_cut = true;
        true
    }

    /// Whether the history file lies in the workspace and says that it begins with the task's first message.
    async fn file_has_the_first_message(&self) -> Result<bool, Stop> {
        let Some(directory) = self.runner.spill_dir.parent().map(Into::into) else {
            return Ok(false);
        };
        let directory: std::path::PathBuf = directory;
        let filed = self
            .watch()
            .wait(tokio::task::spawn_blocking(move || {
                tqa_context::filed(&directory)
            }))
            .await?;
        Ok(filed
            .ok()
            .and_then(Result::ok)
            .flatten()
            .is_some_and(|filed| filed.first_message))
    }

    /// Before a run asks the model anything, when what is left out of the task was ever chosen (ADR-0048). A choice that the
    /// journal doesn't bear out fails the run: nothing is sent, neither with everything in it nor with a part left out that the
    /// person didn't name. And a history file made for another choice goes at once, since the agent may search it (CORE-E-055).
    pub(super) async fn follow_choice(&mut self) -> Result<(), Stop> {
        let Some((choice, parts)) = tqa_context::last_choice(&self.frames) else {
            return Ok(());
        };
        let nothing_out = parts.is_empty();
        if tqa_context::needs_the_whole(&self.frames)? {
            // The runtime loads it again before the run; this is only for one that didn't.
            return Err(Stop::Failed(
                ErrorCode::Internal,
                "what was left out of this task needs a part of it that isn't loaded; nothing was sent".into(),
            ));
        }
        if !tqa_context::choice_is_readable(&self.frames)? {
            // A gateway from before the code couldn't read the event at all.
            let code = if self.runner.gateway_revision >= Some(tqa_types::LEFT_OUT_REVISION) {
                ErrorCode::LeftOutUnreadable
            } else {
                ErrorCode::Internal
            };
            self.failure = Some(tqa_types::RunFailure::ActionNeeded);
            return Err(Stop::Failed(
                code,
                "what was left out of this task can't be read; nothing was sent".into(),
            ));
        }
        let parent = self.runner.spill_dir.parent();
        let Some(directory) = parent.map(std::path::Path::to_path_buf) else {
            return Ok(());
        };
        let making = match &self.runner.filer {
            Some(filer) => self.watch().wait(filer.stop_other(choice)).await?,
            None => false,
        };
        let gone = self
            .watch()
            .wait(tokio::task::spawn_blocking(move || {
                forget_other_choice(&directory, choice, making)
            }))
            .await?;
        if matches!(gone, Ok(Ok(()))) || nothing_out {
            return Ok(());
        }
        tracing::warn!("the history file of another choice could not be removed");
        Err(Stop::Failed(
            ErrorCode::Internal,
            "the task's history file still holds what was left out and can't be removed; nothing was sent. Make the workspace's .tqa folder \
             writable, or bring everything back, then send the message again"
                .into(),
        ))
    }

    /// Before a run's first step: completes the history file, and names it in the summary that counts, which was perhaps made
    /// without one, or nothing would send the model there before the next summary. Only in what this run works with; the
    /// journal stays as it is, and the next run does the same (CORE-E-046).
    pub(super) async fn catch_up_history(&mut self) -> Result<(), Stop> {
        let conversation = &self.runner.conversation_id;
        let whole = tqa_context::history_path(conversation);
        let being_made = tqa_context::history_path_being_made(conversation);
        // While it is being made, the model hears that, and isn't sent to a file that isn't there.
        let path = match self.keep_history(None).await? {
            Making::Done => Some(whole.clone()),
            Making::Beside => Some(being_made),
            Making::Failed => None,
        };
        let Some(seq) = tqa_context::summary_that_counts(&self.frames)? else {
            return Ok(());
        };
        let names = tqa_context::summary_mut(&mut self.frames, seq)
            .is_some_and(|summary| summary.key_paths.contains(&whole));
        // What the journal names is said only of a file that is there: going back takes the old one away (CORE-E-068).
        let stays = path.is_none() && names && self.history_is_there().await?;
        if let Some(summary) = tqa_context::summary_mut(&mut self.frames, seq) {
            self.renamed = Some((seq, summary.clone()));
            tqa_context::forget_being_made(summary);
            // One that is named keeps its place: moved, it would change what the provider has cached (CORE-E-072).
            let keeps = stays || path.as_ref() == Some(&whole);
            summary.key_paths.retain(|path| keeps || *path != whole);
            if let Some(path) = path {
                name_history(summary, path, usize::MAX);
            }
        }
        let sent_there = tqa_context::summary_mut(&mut self.frames, seq)
            .is_some_and(|summary| summary.key_paths.contains(&whole));
        if sent_there && self.file_has_the_first_message().await? {
            return Ok(());
        }
        self.first_message_whole().await
    }

    /// Whether the task's history file lies in the workspace, however old.
    async fn history_is_there(&self) -> Result<bool, Stop> {
        let Some(directory) = self.runner.spill_dir.parent() else {
            return Ok(false);
        };
        let file = directory.join("history.md");
        let there = self
            .watch()
            .wait(tokio::task::spawn_blocking(move || file.is_file()))
            .await?;
        Ok(there.unwrap_or(false))
    }

    /// Keeps the task's history file, beside the spill folder, complete: through `plan`'s replaced turns, or, before a
    /// run's first step, through the last summary's. Whether it is. A file that is complete already isn't touched, one
    /// that is complete through the summary before gets this one's section, and any other is written anew from the
    /// journal: it was never made, could not be written, or is an earlier version's, which left messages out (CORE-E-045,
    /// CORE-E-046). One that still can't be written leaves the task as it was; the next summary or run tries again.
    pub(super) async fn keep_history(
        &mut self,
        plan: Option<&CompactionPlan>,
    ) -> Result<Making, Stop> {
        let summarised = tqa_context::summarised_through(&self.frames);
        let wanted = plan.map(|plan| plan.through_seq).or(summarised);
        let parent = self.runner.spill_dir.parent();
        let Some((through, directory)) = wanted.zip(parent.map(std::path::Path::to_path_buf))
        else {
            return Ok(Making::Failed);
        };
        // The task's long first message belongs into the file when this summary is to cut it, or an earlier one did.
        let first_message = plan.is_some_and(CompactionPlan::files_first_message)
            || tqa_context::first_message_filed(&self.frames)?;
        let choice = tqa_context::last_choice(&self.frames).map(|(seq, _)| seq);
        let place = directory.clone();
        let filed = self
            .watch()
            .wait(tokio::task::spawn_blocking(move || {
                tqa_context::filed(&place)
            }))
            .await?;
        // One that can't be read, is of another choice or lacks the first message, is written anew, or not at all.
        let found = filed
            .ok()
            .and_then(Result::ok)
            .flatten()
            .filter(|found| found.choice == choice && (found.first_message || !first_message));
        let first_message = first_message || found.is_some_and(|found| found.first_message);
        let filed = found.map(|found| found.through);
        // Ahead of the journal: a summary wrote its section and stopped before it was journaled.
        if filed == Some(through) || (plan.is_none() && filed > summarised) {
            return Ok(Making::Done);
        }
        let mut append = plan.is_some() && filed.is_some() && filed == summarised;
        let mut text = String::new();
        if !append {
            match self.made_from_pages(&directory, first_message).await? {
                None => match tqa_context::recorded_history_with(&self.frames, first_message) {
                    Ok(recorded) => text = recorded,
                    // The memory lacks turns that belong into it.
                    Err(_) if is_cut(&self.frames) => return Ok(Making::Failed),
                    Err(error) => return Err(error.into()),
                },
                // What is there now is complete through the last summary; this one's section goes behind it.
                Some(Making::Done) if plan.is_some() => append = true,
                Some(making) => return Ok(making),
            }
        }
        if let Some(plan) = plan {
            text.push_str(&tqa_context::history_section(
                through,
                &plan.replaced_text(),
            ));
        }
        let written = self
            .watch()
            .wait(tokio::task::spawn_blocking(move || {
                let filed = tqa_context::Filed {
                    through,
                    first_message,
                    choice,
                };
                tqa_context::write_history_as(&directory, &text, append, filed)
            }))
            .await?;
        match written {
            Ok(Ok(())) => Ok(Making::Done),
            Ok(Err(error)) => {
                tracing::warn!(%error, "compaction: the history file could not be written");
                Ok(Making::Failed)
            }
            Err(_) => Ok(Making::Failed),
        }
    }

    /// Makes the file from the stored journal, where the memory holds only the end of the task, or the task is long; `None` when
    /// it is to be made from memory, as there is no summary yet or no stored journal to ask for (CORE-E-051).
    async fn made_from_pages(
        &self,
        directory: &std::path::Path,
        first_message: bool,
    ) -> Result<Option<Making>, Stop> {
        let events = self
            .frames
            .iter()
            .rev()
            .find_map(super::journal::sequence)
            .unwrap_or(tqa_types::Seq::ZERO);
        let Some((filer, through)) = self
            .runner
            .filer
            .as_ref()
            .zip(tqa_context::summarised_through(&self.frames))
            .filter(|(filer, _)| is_cut(&self.frames) || filer.is_long(events))
        else {
            return Ok(None);
        };
        let wanted = tqa_context::Filed {
            through,
            first_message,
            choice: tqa_context::last_choice(&self.frames).map(|(seq, _)| seq),
        };
        let making = filer.make(directory.to_path_buf(), wanted, events);
        Ok(Some(self.watch().wait(making).await?))
    }

    /// Returns the model's summary, `None` when it is unusable, or the run's interruption.
    async fn summarise(
        &mut self,
        plan: &CompactionPlan,
        capacity: u32,
        step_attempt: u32,
    ) -> Result<Option<CompactionSummary>, Stop> {
        // The summary request plans its own output, so it is measured against the whole window, not against the
        // step's capacity, which already left room for the step's output: taking the summary's output from that again
        // left a large Max output's conversation no room at all (CORE-U-095).
        let window = request::window_capacity(self)?;
        let output = self.summary_output(capacity, window)?;
        let named = output_bytes(output) * usize::try_from(ROOM_NAMED_PERCENT).unwrap_or(100) / 100;
        let prompt_tokens = u64::from(estimate(tqa_prompt::COMPACTION_PROMPT).tokens);
        let input_tokens = u64::from(window)
            .saturating_sub(prompt_tokens)
            .saturating_sub(u64::from(output))
            .saturating_sub(u64::from(estimate(INPUT_PREFIX).tokens) + 16)
            .saturating_sub(u64::from(estimate(&tqa_prompt::summary_room(named)).tokens));
        // As dense as the route's requests are, or the summary's own would be refused like the step's (CORE-E-049).
        let input_tokens = request::count(self, &self.frames)
            .await?
            .density()
            .fit(input_tokens);
        let max_bytes = usize::try_from(input_tokens.saturating_mul(BYTES_PER_TOKEN_TIMES_TWO) / 2)
            .unwrap_or(usize::MAX);
        let input = plan.input_text(max_bytes);
        let asked = |room: usize| {
            text_message(
                Role::User,
                format!(
                    "{INPUT_PREFIX}{input}]\n\n{}",
                    tqa_prompt::summary_room(room)
                ),
            )
        };
        let mut request = CompletionRequest {
            messages: vec![
                text_message(Role::System, tqa_prompt::COMPACTION_PROMPT.into()),
                asked(named),
            ],
            max_output: Some(output),
            run_id: self.context.run_id.clone(),
            ..CompletionRequest::default()
        };
        let (mut attempt, mut throttles) = (1, Throttles::default());
        let mut asked_shorter = false;
        self.unheard = None;
        let reason = loop {
            let mut meter = OutputMeter::default();
            let text = self.collect(request.clone(), &mut meter).await;
            self.record_usage(&meter).await?;
            match text? {
                Ok((text, cut)) => match parse_summary(&text) {
                    Ok(summary) => return Ok(Some(summary)),
                    // Cut at the output limit: once more, for half the length. Any other unreadable one would come again.
                    Err(_) if cut && !asked_shorter => {
                        asked_shorter = true;
                        request.messages[1] = asked(named / 2);
                    }
                    Err(_) if cut => break "cut at the output limit".into(),
                    Err(reason) => break reason.to_owned(),
                },
                // A throttle is waited out without spending an attempt, visibly and within the run's clock, as for
                // a step.
                Err(error @ LlmError::Throttled { retry_after, .. }) => {
                    self.wait_out(retry_after, &error, step_attempt, &mut throttles)
                        .await?;
                }
                // A busy server is waited for as for a step, out of the same two minutes (CORE-U-120); another
                // retryable transport failure waits like a step's retry, within the run's clock.
                Err(error) => match self.wait_for_busy(&error, step_attempt).await? {
                    Some(Ok(())) => {}
                    Some(Err(reason)) => break reason,
                    None => match self.summary_retry_delay(attempt, &error)? {
                        Some(delay) => {
                            self.watch().wait(self.runner.sleeper.sleep(delay)).await?;
                            attempt += 1;
                        }
                        None => break super::model::provider_reason(&error),
                    },
                },
            }
        };
        self.unheard = (reason == NO_FIRST_WORD.code()).then(|| self.route().name.clone());
        // A bounded code only: the summary's text never reaches a log.
        tracing::warn!(
            reason = %reason,
            "compaction summary unusable; using the deterministic summary"
        );
        Ok(None)
    }

    /// The summary request's output budget: the route's declared output, else [`COMPACTION_DEFAULT_OUTPUT_TOKENS`] up
    /// to half the input `capacity`; at most half the `window`, so the conversation it summarises always has the other
    /// half (CORE-U-095); within the run's remaining output, and never less than [`COMPACTION_OUTPUT_TOKENS`]. A model
    /// that thinks first spends part of it on reasoning; with 1024 tokens a real model spent them all there, and the
    /// summary never came (CORE-U-057).
    fn summary_output(&self, capacity: u32, window: u32) -> Result<u32, Stop> {
        let budget = self
            .route()
            .max_output
            .unwrap_or_else(|| COMPACTION_DEFAULT_OUTPUT_TOKENS.min(capacity / 2))
            .min(window / 2)
            .min(self.remaining_output()?);
        Ok(budget.max(COMPACTION_OUTPUT_TOKENS))
    }
    /// Waits out a throttle without spending an attempt, reported like a step's wait: once per changed delay, and again
    /// after a long unchanged wait.
    async fn wait_out(
        &mut self,
        retry_after: Duration,
        error: &LlmError,
        step_attempt: u32,
        throttles: &mut Throttles,
    ) -> Result<(), Stop> {
        let delay = retry_after.min(RETRY_CAP);
        if throttles.report(delay, self.runner.clock.now()) {
            self.emit(Event::ProviderRetry {
                provider_code: None,
                attempt: step_attempt,
                delay_ms: millis(delay),
                reason: super::model::provider_reason(error),
                provider_message: error.provider_message(),
                fallback_problem: None,
            })
            .await?;
        }
        self.watch().wait(self.runner.sleeper.sleep(delay)).await?;
        Ok(())
    }

    /// The wait before another summary attempt, or `None` when the failure is not retryable or the
    /// [`SUMMARY_RETRY_ATTEMPTS`] are spent. It honours a server's retry-after like a step's retry.
    fn summary_retry_delay(
        &self,
        attempt: u32,
        error: &LlmError,
    ) -> Result<Option<Duration>, Stop> {
        // A living server that writes nothing takes many minutes of the run's time for each request, and our own summary
        // needs no server (CORE-E-087).
        if error.code() == NO_FIRST_WORD.code() {
            return Ok(None);
        }
        let policy = RetryPolicy::new(SUMMARY_RETRY_ATTEMPTS + 1, RETRY_BASE, RETRY_CAP, true)
            .map_err(|_| CoreError::Internal("invalid retry constants"))?;
        let mut jitter = self
            .runner
            .jitter
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        policy
            .next_delay(attempt, error, jitter.as_mut())
            .map_err(|_| CoreError::Internal("invalid summary attempt").into())
    }

    /// Streams one summary response without emitting its deltas: its text, and whether the output limit cut it. A provider or stream failure is returned as is;
    /// cancellation, shutdown and the wall clock stop the run.
    async fn collect(
        &mut self,
        request: CompletionRequest,
        meter: &mut OutputMeter,
    ) -> Result<Result<(String, bool), LlmError>, Stop> {
        let asked = self.runner.clock.now();
        let provider = self.provider().clone();
        let started = provider.complete(request, self.children.child_token());
        let mut stream = match self.answered(asked, started).await? {
            Ok(stream) => stream,
            Err(error) => return Ok(Err(error)),
        };
        let mut assembler = StreamAssembler::new(StreamLimits::RECOMMENDED);
        while let Some(chunk) = self.answered(asked, stream.next()).await? {
            self.heard(asked, &chunk);
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(error) => return Ok(Err(error)),
            };
            meter.observe(&chunk);
            if let Err(error) = assembler.push(&chunk) {
                return Ok(Err(error));
            }
        }
        Ok(assembler.finish().map(|response| {
            let cut = matches!(response.finish_reason, Some(FinishReason::Length));
            (response.text, cut)
        }))
    }
}

fn text_message(role: Role, text: String) -> Message {
    Message {
        role,
        content: vec![ContentPart::Text(text)],
        tool_calls: vec![],
        tool_call_id: None,
        name: None,
    }
}

/// Accepts one JSON object, optionally inside a single Markdown code fence, whose fields meet
/// the summary bounds; otherwise `parse` or `bounds`.
fn parse_summary(text: &str) -> Result<CompactionSummary, &'static str> {
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|inner| inner.strip_suffix("```"))
        .unwrap_or(trimmed);
    let summary: CompactionSummary = serde_json::from_str(body.trim()).map_err(|_| "parse")?;
    summary.validate().map_err(|_| "bounds")?;
    Ok(summary)
}

/// Names the task's history file among a summary's key paths, once; a full list gives up its last path for it, since
/// the history holds the text every other path came from (CORE-E-043). So does a summary that the path makes too large
/// with its oldest items: the journal takes none larger, nor one of the runtime's own past its `room` (CORE-E-050).
fn name_history(summary: &mut CompactionSummary, path: String, room: usize) {
    if summary.key_paths.contains(&path) {
        return;
    }
    if summary.key_paths.len() >= tqa_types::MAX_COMPACTION_ITEMS {
        summary.key_paths.pop();
    }
    summary.key_paths.push(path);
    shorten(summary, room);
}

/// Whether a request that needs `needed` tokens is past the point where a summary is made.
fn over_threshold(needed: u64, capacity: u32) -> bool {
    needed.saturating_mul(100) > u64::from(capacity).saturating_mul(COMPACT_AT_PERCENT)
}

/// The bytes that `tokens` of output hold, as the runtime estimates.
fn output_bytes(tokens: u32) -> usize {
    usize::try_from(u64::from(tokens) * BYTES_PER_TOKEN_TIMES_TWO / 2).unwrap_or(usize::MAX)
}

/// Drops the oldest items of a summary until the journal takes it and, written out, it has at most `room` bytes.
fn shorten(summary: &mut CompactionSummary, room: usize) {
    let too_large = |summary: &CompactionSummary| {
        summary.validate().is_err()
            || serde_json::to_string(summary).is_ok_and(|text| text.len() > room)
    };
    while too_large(summary) {
        let lists = [
            &mut summary.done,
            &mut summary.open_errors,
            &mut summary.decisions,
            &mut summary.pending,
            &mut summary.key_paths,
        ];
        // Never a list's newest: one item in each is far below the bound.
        let longest = lists.into_iter().max_by_key(|list| list.len());
        let Some(list) = longest.filter(|list| list.len() > 1) else {
            return;
        };
        list.remove(0);
    }
}
