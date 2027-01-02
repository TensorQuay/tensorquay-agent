//! An agent that has nothing to say (CORE-E-081 to CORE-E-084): an empty answer is asked for once more, in words, and a second
//! one ends the run well where nobody waits for words. Whoever waits hears only of a failed run, so there it fails.
use super::super::session::{Execution, Stop};
use crate::limits::MODEL_ATTEMPTS;
use std::time::{Duration, Instant};
use tqa_context::{EMPTY_RETRY, FALLBACK_RETRY_PREFIX};
use tqa_llm::{Completion, FinishReason, LlmError, StreamChunk, TimeoutKind};
use tqa_types::{ErrorCode, Event, ServerFrame, ToolFailure, ToolStatus, TurnOrigin};

/// What reaches a helper's lead, and the other members of a channel.
const TO_LEAD: &str = "send_to_lead";
const TO_CHANNEL: &str = "channel_post";

impl Execution<'_> {
    /// Waits for what a request brings next, as every wait of a run does.
    pub(in crate::runner) async fn answered<F: Future>(
        &mut self,
        asked: Instant,
        next: F,
    ) -> Result<F::Output, Stop> {
        let came = self.watch().wait(next).await;
        came.map_err(|stop| self.time_up(stop, asked))
    }

    /// Takes note of what a request brought: the model's first word ends the silence, and a request that was cut without one
    /// adds its whole time to it.
    pub(in crate::runner) fn heard(
        &mut self,
        asked: Instant,
        piece: &Result<StreamChunk, LlmError>,
    ) {
        match piece {
            Ok(chunk) if chunk.is_word() => {
                self.silence = Duration::ZERO;
                self.unheard = None;
            }
            Err(LlmError::Timeout(TimeoutKind::FirstWord)) => {
                self.silence = self.silent_for(asked);
            }
            _ => {}
        }
    }

    /// How long the run has waited without a word since its last one: for requests that were cut, and for the one of `asked`.
    fn silent_for(&self, asked: Instant) -> Duration {
        let waited = self.runner.clock.now().saturating_duration_since(asked);
        self.silence.saturating_add(waited)
    }

    /// What ends the run when `stop` came during a request. Where a request was cut for its silence, no word came since and at
    /// least half of the run's time went by like that, the server's silence is the reason, not the work (CORE-E-100). Without
    /// such a cut, or after a shorter wait, nothing is proven: a model that thinks out of sight sends no sign of it.
    fn time_up(&mut self, stop: Stop, asked: Instant) -> Stop {
        let proven = !self.silence.is_zero() && self.silent_for(asked) >= self.wall_limit() / 2;
        if !proven || !matches!(stop, Stop::Failed(ErrorCode::Budget, _)) {
            return stop;
        }
        let silence = LlmError::Timeout(TimeoutKind::FirstWord);
        self.provider_failure(&silence, silence.code().to_owned())
    }

    /// Whether `response`, an empty answer in `step`, completes the run: its provider calls it finished, the agent was asked
    /// about it with the last words of the request, and the run did what it was opened for. A text-protocol server is known to
    /// lose answers (CORE-U-055), so its silence proves nothing.
    pub(super) fn silence_completes(&self, response: &Completion, step: u32) -> bool {
        response.finish_reason == Some(FinishReason::Stop)
            && !self.is_fallback()
            && self.asked_last(step)
            && self.needs_no_words()
    }

    /// Whether the empty answer that just came in `step` was its last try. Counted in the journal, so a restart doesn't
    /// begin again.
    pub(super) fn last_empty_try(&self, step: u32) -> bool {
        self.asked_again(step) + 1 >= MODEL_ATTEMPTS
    }

    fn asked_again(&self, step: u32) -> u32 {
        self.retried_for(step, EMPTY_RETRY)
    }

    /// Whether `step`'s last correction asked about an empty answer. A later one, of a call that couldn't be read, takes its
    /// place in the request, and silence after that one is asked about first.
    fn asked_last(&self, step: u32) -> bool {
        self.retries(step)
            .filter(|why| *why == EMPTY_RETRY || why.starts_with(FALLBACK_RETRY_PREFIX))
            .last()
            == Some(EMPTY_RETRY)
    }

    /// Why this run's `step` was asked again, each time.
    fn retries(&self, step: u32) -> impl Iterator<Item = &str> {
        self.frames.iter().filter_map(move |frame| match frame {
            ServerFrame::Event {
                run_id,
                step: Some(number),
                event: Event::ProviderRetry { reason, .. },
                ..
            } if *run_id == self.context.run_id && *number == step => Some(reason.as_str()),
            _ => None,
        })
    }

    /// How often this run's `step` was asked again for `why`.
    fn retried_for(&self, step: u32, why: &str) -> u32 {
        let asked = self.retries(step).filter(|reason| *reason == why).count();
        u32::try_from(asked).unwrap_or(u32::MAX)
    }

    /// Whether the task has a lead. A task outside a team has the helpers' tool too, known by name and never offered, so that a
    /// call to it is refused in words.
    fn is_helper(&self) -> bool {
        self.runner
            .tools
            .get(TO_LEAD)
            .is_some_and(|tool| tool.offered())
    }

    /// Whether `error` is the last request this route gets in which a living server wrote no word. Each may take many
    /// minutes: where another route is left it is asked at once (CORE-E-099), else there is a second one and no third
    /// (CORE-E-086), a silent summary's being the first. Counted in the journal, as above.
    pub(super) fn last_silent_try(&self, error: &LlmError) -> bool {
        matches!(error, LlmError::Timeout(TimeoutKind::FirstWord))
            && (self.route_left()
                || self.unheard.is_some()
                || self
                    .context
                    .step
                    .is_some_and(|step| self.retried_for(step, error.code()) > 0))
    }

    /// After a summary that was met with silence the step goes to the next route at once, if one is left; whether it did.
    /// A second wait of that length would take a local route's whole run (CORE-E-087). Where none is left, the summary's request
    /// was the first of the two, until the model writes a word (CORE-E-100).
    pub(super) async fn leave_unheard(&mut self) -> Result<bool, Stop> {
        // Another route may have been chosen since: its server was asked nothing yet.
        let here = self.unheard.as_ref() == Some(&self.route().name);
        let reason = LlmError::Timeout(TimeoutKind::FirstWord).code().to_owned();
        let left = here && self.switch_route(reason).await?;
        if left || !here {
            self.unheard = None;
        }
        Ok(left)
    }

    /// Nobody waits for the run's words: a watcher opened it, a helper's own too, since nothing new is no news for its lead; or
    /// the person who did sees the work it did on the page. A channel, a helper's lead and another task see nothing of it:
    /// they must have heard from the agent in this run.
    fn needs_no_words(&self) -> bool {
        // The message that opened the run stands in every history, however short it was cut, and none comes during a run.
        let opened = self
            .frames
            .iter()
            .enumerate()
            .rev()
            .find_map(|(at, frame)| {
                let ServerFrame::Event { event, .. } = frame else {
                    return None;
                };
                let Event::MessageUser {
                    channel_wake,
                    origin,
                    ..
                } = event
                else {
                    return None;
                };
                Some((at, channel_wake.is_some(), origin.as_deref()))
            });
        let Some((at, channel, origin)) = opened else {
            return false;
        };
        let run = &self.frames[at..];
        match origin {
            _ if channel => heard(run, TO_CHANNEL),
            Some(TurnOrigin::Watcher { .. }) => true,
            Some(TurnOrigin::Task { .. }) => false,
            None if self.is_helper() => heard(run, TO_LEAD),
            None => events(run).any(ran),
        }
    }
}

fn events(run: &[ServerFrame]) -> impl Iterator<Item = &Event> {
    run.iter().filter_map(|frame| match frame {
        ServerFrame::Event { event, .. } => Some(event),
        _ => None,
    })
}

/// Whether `event` ends a call that really ran: it went well, or its command ended badly or at its time limit. One that was
/// refused, couldn't be made or was interrupted did nothing anybody can count on.
fn ran(event: &Event) -> bool {
    match event {
        Event::ToolEnd {
            status: ToolStatus::Ok,
            ..
        } => true,
        Event::ToolEnd {
            status: ToolStatus::Error,
            exit_code,
            failure,
            ..
        } => {
            let timed_out = |failure: &ToolFailure| failure.code() == "timeout";
            exit_code.is_some() || failure.as_ref().is_some_and(timed_out)
        }
        _ => false,
    }
}

/// Whether a call of `tool` in `run` went through.
fn heard(run: &[ServerFrame], tool: &str) -> bool {
    let done = |id| {
        events(run).any(|event| {
            matches!(event, Event::ToolResult { call_id, status: ToolStatus::Ok, .. } if call_id == id)
        })
    };
    events(run).any(|event| {
        matches!(event, Event::ToolCall { call_id, name, .. } if name == tool && done(call_id))
    })
}
