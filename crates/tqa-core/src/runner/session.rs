//! Per-invocation ownership and the only event append path.
use super::{Runner, journal, watch::Watch};
use crate::{CoreError, EventContext, RunOutcome, SinkError, limits::LOCAL_PROJECTION_TIMESTAMP};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tqa_context::{CappedResult, ContextError};
use tqa_tools::{ToolError, ToolOutput};
use tqa_types::{BudgetKind, ErrorCode, Event, RunId, ServerFrame, ToolStatus};

pub(super) enum Stop {
    Cancel,
    Shutdown,
    Failed(ErrorCode, String),
    Error(CoreError),
}
impl Stop {
    pub fn wall_clock() -> Self {
        Self::Failed(ErrorCode::Budget, "budget.wall_clock".into())
    }
}
impl From<CoreError> for Stop {
    fn from(error: CoreError) -> Self {
        Self::Error(error)
    }
}
impl From<tqa_context::ProjectionError> for Stop {
    fn from(error: tqa_context::ProjectionError) -> Self {
        CoreError::History(error).into()
    }
}

pub(super) struct Execution<'a> {
    pub runner: &'a Runner,
    pub frames: Vec<ServerFrame>,
    /// How many of `frames` the run was given; the rest are its own.
    given: usize,
    /// The given summary that names the history file for this run only, as it was (CORE-E-046).
    pub renamed: Option<(tqa_types::Seq, tqa_types::CompactionSummary)>,
    /// The events of which this run's view says that they didn't file the first message (CORE-E-071).
    pub unfiled: Vec<tqa_types::Seq>,
    /// It had no room for the whole of it, so it stays cut to the run's end.
    pub first_message_stays_cut: bool,
    pub context: EventContext,
    pub cancel: CancellationToken,
    pub shutdown: CancellationToken,
    pub children: CancellationToken,
    /// Each started tool call's worker: the call, its result, and whether the screen before it was kept.
    pub jobs: JoinSet<(journal::Call, Result<ToolOutput, ToolError>, bool)>,
    pub spills: JoinSet<Result<CappedResult, ContextError>>,
    pub step_started: Option<Instant>,
    /// 0 for the conversation's own route, otherwise the 1-based fallback index.
    pub active_route: usize,
    /// Whether the active route was restored from this run's journal.
    pub route_synced: bool,
    /// The provider's own words, sanitised, for the `run.failed` of a provider failure (CORE-U-052).
    pub provider_message: Option<String>,
    /// The size of the request that the model's server refused for its length, for the `run.failed` (CORE-E-049).
    pub too_long: Option<tqa_types::TooLong>,
    /// What this run learned from such a refusal, and the estimate of the request it last sent (CORE-E-049).
    pub refused: super::model::Refused,
    /// And its own error code (CORE-U-106).
    pub provider_code: Option<String>,
    /// What kind of failure ends the run, where its code alone doesn't say (ADR-0048, section 14).
    pub failure: Option<tqa_types::RunFailure>,
    /// The PDF pages this run drew for the model, so a page shown on every request is drawn once (CORE-U-092).
    pub drawn_pages: std::sync::Mutex<super::model::DrawnPages>,
    /// The files this run's requests go without, since the model's server failed with them (CORE-U-102).
    pub held_media: super::model::HeldMedia,
    /// The route whose server wrote no word for a summary: a step on it goes to the next one, if one is left (CORE-E-087).
    pub unheard: Option<String>,
    /// How long requests that were cut waited for a word since the run's last one (CORE-E-100).
    pub silence: Duration,
    /// The step whose link waits `link_waited` totals: the budget is per step (CORE-U-062).
    pub link_step: Option<u32>,
    /// What the step waited for a busy model server (CORE-E-092).
    pub busy: super::busy::Busy,
    pub link_waited: std::time::Duration,
    /// The one retry with the tools declared natively after a swallowed text-protocol reply (CORE-U-065).
    pub native_retry: super::model::NativeRetry,
}
impl<'a> Execution<'a> {
    pub fn new(
        runner: &'a Runner,
        history: Vec<ServerFrame>,
        cancel: CancellationToken,
        shutdown: CancellationToken,
    ) -> Self {
        Self {
            runner,
            given: history.len(),
            frames: history,
            renamed: None,
            unfiled: Vec::new(),
            first_message_stays_cut: false,
            context: EventContext::default(),
            cancel,
            shutdown,
            children: CancellationToken::new(),
            jobs: JoinSet::new(),
            spills: JoinSet::new(),
            step_started: None,
            active_route: 0,
            route_synced: false,
            provider_message: None,
            too_long: None,
            refused: super::model::Refused::default(),
            provider_code: None,
            failure: None,
            drawn_pages: std::sync::Mutex::default(),
            held_media: super::model::HeldMedia::default(),
            native_retry: super::model::NativeRetry::default(),
            unheard: None,
            silence: Duration::ZERO,
            link_step: None,
            busy: super::busy::Busy::default(),
            link_waited: std::time::Duration::ZERO,
        }
    }
    pub fn run_id(&self) -> Result<RunId, Stop> {
        self.context
            .run_id
            .clone()
            .ok_or_else(|| CoreError::Internal("missing active run").into())
    }
    /// The start of a name the runtime gives a call: who made it, then the run, the step and the attempt. Every run
    /// counts its steps from one, so only the run, by its message's number, keeps two calls of a task apart: in the
    /// history the model reads and in the names of the files that hold long results (CORE-U-111).
    pub fn call_name(&self, maker: &str, step: u32, attempt: u32) -> Result<String, Stop> {
        let run = self.run_id()?;
        let run = run.as_str().strip_prefix("r-").unwrap_or(run.as_str());
        Ok(format!("{maker}-{run}-{step}-{attempt}"))
    }
    pub fn watch(&self) -> Watch {
        Watch {
            cancel: self.cancel.clone(),
            shutdown: self.shutdown.clone(),
            sleeper: self.runner.sleeper.clone(),
            remaining: self.wall_limit().saturating_sub(self.elapsed()),
        }
    }
    pub fn guard(&self) -> Result<(), Stop> {
        if self.shutdown.is_cancelled() {
            return Err(Stop::Shutdown);
        }
        if self.cancel.is_cancelled() {
            return Err(Stop::Cancel);
        }
        if self.context.run_id.is_some() && self.elapsed() >= self.wall_limit() {
            return Err(Stop::wall_clock());
        }
        Ok(())
    }
    pub fn elapsed(&self) -> Duration {
        let completed = self
            .frames
            .iter()
            .filter_map(|frame| match frame {
                ServerFrame::Event {
                    run_id,
                    event: Event::StepCompleted { duration_ms, .. },
                    ..
                } if *run_id == self.context.run_id => Some(Duration::from_millis(*duration_ms)),
                _ => None,
            })
            .fold(Duration::ZERO, Duration::saturating_add);
        completed.saturating_add(self.active_step_time())
    }
    pub fn active_step_time(&self) -> Duration {
        self.step_started.map_or(Duration::ZERO, |start| {
            self.runner.clock.now().saturating_duration_since(start)
        })
    }
    pub fn wall_limit(&self) -> Duration {
        Duration::from_secs(u64::from(self.runner.limits.wall_clock_secs))
    }
    pub async fn emit(&mut self, event: Event) -> Result<tqa_types::Seq, Stop> {
        self.guard()?;
        // A run faster than its journal is emptied waits here, where Stop and the run's own time still count.
        if self.runner.sink.nearly_full() {
            // Boxed: every run's future would carry this wait (clippy::large_futures).
            Box::pin(self.watch().wait(self.runner.sink.room())).await?;
        }
        self.append(event).await
    }
    pub async fn append(&mut self, event: Event) -> Result<tqa_types::Seq, Stop> {
        if self.shutdown.is_cancelled() {
            return Err(Stop::Shutdown);
        }
        let context = self.context.clone();
        let (kept, seq) = if matches!(event, Event::ToolOutput { .. }) {
            let seq = self.runner.sink.emit(event.clone(), context).await;
            (tqa_context::kept(event), seq)
        } else {
            (event.clone(), self.runner.sink.emit(event, context).await)
        };
        let seq = seq.map_err(CoreError::Sink)?;
        if let Event::Compaction { through_seq, .. } = &kept {
            let before =
                tqa_context::summarised_through(&self.frames).unwrap_or(tqa_types::Seq::ZERO);
            tqa_context::forget_states(&mut self.frames, before, *through_seq);
        }
        self.record(
            ServerFrame::Event {
                seq,
                run_id: self.context.run_id.clone(),
                step: self.context.step,
                ts: LOCAL_PROJECTION_TIMESTAMP.into(),
                event: kept,
            },
            seq,
        )?;
        Ok(seq)
    }
    pub fn record(&mut self, frame: ServerFrame, seq: tqa_types::Seq) -> Result<(), Stop> {
        let previous = self.frames.iter().rev().find_map(journal::sequence);
        if seq == tqa_types::Seq::ZERO || previous.is_some_and(|value| value.next() != Some(seq)) {
            return Err(CoreError::Sink(SinkError {
                code: ErrorCode::SeqGap,
            })
            .into());
        }
        self.frames.push(frame);
        Ok(())
    }
    pub async fn resolve(
        &mut self,
        result: Result<RunOutcome, Stop>,
    ) -> Result<RunOutcome, CoreError> {
        let stop = match result {
            Ok(outcome) => return Ok(outcome),
            Err(stop) => stop,
        };
        self.children.cancel();
        let result = match stop {
            Stop::Shutdown => return Ok(RunOutcome::Interrupted),
            Stop::Error(error) => return Err(error),
            Stop::Cancel => self.close_run(None).await,
            Stop::Failed(code, reason) => self.close_run(Some((code, reason))).await,
        };
        match result {
            Ok(outcome) => Ok(outcome),
            Err(Stop::Shutdown) => Ok(RunOutcome::Interrupted),
            Err(Stop::Error(error)) => Err(error),
            Err(_) => Err(CoreError::Internal(
                "terminal append interrupted unexpectedly",
            )),
        }
    }
    async fn close_run(
        &mut self,
        failure: Option<(ErrorCode, String)>,
    ) -> Result<RunOutcome, Stop> {
        let run_id = self.run_id()?;
        let content = match &failure {
            // In words: the reason may be a code of the page's.
            Some((ErrorCode::Budget, reason)) => format!(
                "stopped: {}",
                match reason.as_str() {
                    "budget.wall_clock" => "the run ran out of time",
                    "budget.output_tokens" => "the run reached its output limit",
                    reason => reason,
                }
            ),
            Some(_) => "stopped: the run failed".into(),
            None => "stopped: the run was cancelled".into(),
        };
        let calls = journal::attempts(&self.frames)
            .into_iter()
            .filter(|attempt| attempt.context.run_id.as_ref() == Some(&run_id))
            .flat_map(|attempt| attempt.calls)
            .filter(|call| call.result.is_none())
            .collect::<Vec<_>>();
        for call in calls {
            // A tool's own words of a stop never get here: the run is over before they come.
            let words = match tqa_tools::in_doubt(&call.name) {
                Some(words) if call.started => format!("{content}. {words}"),
                _ => content.clone(),
            };
            self.close_call(&call, ToolStatus::Cancelled, &words)
                .await?;
        }
        self.context.run_id = Some(run_id.clone());
        let provider_message = self.provider_message.take();
        let too_long = self.too_long.take();
        let provider_code = self.provider_code.take();
        let kind = self.failure.take();
        if let Some((code, reason)) = failure {
            self.append(Event::RunFailed {
                run_id,
                code,
                reason: reason.clone(),
                provider_message: provider_message.filter(|_| code == ErrorCode::ProviderError),
                too_long: too_long.filter(|_| code == ErrorCode::ProviderError),
                provider_code: provider_code.filter(|_| code == ErrorCode::ProviderError),
                failure: Some(kind.unwrap_or(tqa_types::RunFailure::of(code))),
            })
            .await?;
            Ok(RunOutcome::Failed { code, reason })
        } else {
            self.append(Event::RunCancelled {
                run_id,
                cause: None,
            })
            .await?;
            Ok(RunOutcome::Cancelled)
        }
    }
    pub async fn close_call(
        &mut self,
        call: &journal::Call,
        status: ToolStatus,
        content: &str,
    ) -> Result<(), Stop> {
        self.context = call.context.clone();
        for event in journal::closing(call, status, content) {
            self.append(event).await?;
        }
        Ok(())
    }
    pub async fn warnings(&mut self) -> Result<(), Stop> {
        let completed = self.frames.iter().filter(|frame| matches!(frame,
            ServerFrame::Event { run_id, event: Event::StepCompleted { .. }, .. } if *run_id == self.context.run_id)).count();
        let elapsed = self.elapsed();
        let measures = [
            (
                BudgetKind::Steps,
                u64::try_from(completed).unwrap_or(u64::MAX),
                u64::from(self.runner.limits.max_steps),
            ),
            (
                BudgetKind::WallClock,
                millis(elapsed),
                u64::from(self.runner.limits.wall_clock_secs) * 1000,
            ),
        ];
        for (budget, used, limit) in measures {
            let warned = self.frames.iter().any(|frame| matches!(frame, ServerFrame::Event { run_id, event: Event::BudgetWarning { budget: previous, .. }, .. }
                if *run_id == self.context.run_id && *previous == budget));
            if warned || used.saturating_mul(5) < limit.saturating_mul(4) {
                continue;
            }
            let divisor = if budget == BudgetKind::WallClock {
                1000
            } else {
                1
            };
            let (used, limit) = (used / divisor, limit / divisor);
            self.emit(Event::BudgetWarning {
                budget,
                used,
                limit,
            })
            .await?;
        }
        Ok(())
    }
    /// The history as the run was given it, without the run's own events: those have a time of their own here, and the
    /// journal's are the ones to go on with (CORE-U-110). Only the states that a summary of this run replaced are gone.
    pub fn into_given(mut self) -> Vec<ServerFrame> {
        self.frames.truncate(self.given);
        if let Some((seq, before)) = self.renamed.take()
            && let Some(summary) = tqa_context::summary_mut(&mut self.frames, seq)
        {
            *summary = before;
        }
        tqa_context::first_message_filed_again(&mut self.frames, &self.unfiled);
        self.frames
    }
    pub async fn join_workers(&mut self) {
        self.children.cancel();
        while self.jobs.join_next().await.is_some() {}
        while self.spills.join_next().await.is_some() {}
    }
}
pub(super) fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
