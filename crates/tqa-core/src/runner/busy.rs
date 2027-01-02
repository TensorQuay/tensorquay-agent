//! Waiting for a busy model server (CORE-E-091 to CORE-E-098). It says that it has no room now (429, 503, 529, or an
//! overload inside the stream), not that anything is wrong, so the three short tries of a failure were over long before
//! its room was back. A step waits for it about two minutes in all, its summary's waits included, and takes none of its
//! tries for that. Only where no other route is left to ask; an empty account is no busy server.
use super::{
    model::provider_reason,
    session::{Execution, Stop, millis},
};
use crate::limits::{BUSY_TOTAL, BUSY_WAITS};
use std::{sync::PoisonError, time::Duration};
use tqa_llm::LlmError;
use tqa_types::Event;

/// What one step waited for a busy server so far.
#[derive(Debug, Default)]
pub(super) struct Busy {
    /// The step it counts for; none for a summary outside one.
    step: Option<u32>,
    waits: usize,
    waited: Duration,
}

/// What a busy answer asks of the run.
#[derive(Debug, PartialEq)]
enum Next {
    Wait(Duration),
    /// The server named a time that is past what is left: asked any earlier, it would only be busy again.
    Asked(Duration),
    /// The two minutes are over.
    Over,
}

impl Busy {
    /// The wait after one more busy answer. The server's own time is kept as it is, never cut short; from its second
    /// answer on it is no shorter than our own, so a server that always says one second isn't asked a hundred times.
    /// `fraction` moves our own waits by up to a quarter either way, so that a team's agents come back apart.
    fn next(&mut self, asked: Option<Duration>, fraction: f64) -> Next {
        let own = |index: usize| {
            BUSY_WAITS
                .get(index)
                .map(|wait| wait.mul_f64(0.75 + fraction.clamp(0.0, 1.0) / 2.0))
        };
        let left = BUSY_TOTAL.saturating_sub(self.waited);
        let wait = match (asked, self.waits.checked_sub(1)) {
            (Some(asked), _) if asked > left => return Next::Asked(asked),
            (Some(asked), None) => asked,
            (Some(asked), Some(before)) => match own(before) {
                Some(own) => own.max(asked),
                None => return Next::Over,
            },
            (None, _) => match own(self.waits) {
                Some(own) => own,
                None => return Next::Over,
            },
        };
        if left.is_zero() {
            return Next::Over;
        }
        let wait = wait.min(left);
        self.waits += 1;
        self.waited += wait;
        Next::Wait(wait)
    }
}

impl Execution<'_> {
    /// Waits for a busy server before its next request: `Ok` says to ask again, the inner error why the run asks no
    /// more; `None` for a failure of another kind, or where another route is left to take over.
    pub(super) async fn wait_for_busy(
        &mut self,
        error: &LlmError,
        attempt: u32,
    ) -> Result<Option<Result<(), String>>, Stop> {
        if !error.busy() || self.route_left() {
            return Ok(None);
        }
        if self.busy.step != self.context.step {
            self.busy = Busy {
                step: self.context.step,
                ..Busy::default()
            };
        }
        let fraction = self
            .runner
            .jitter
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next_fraction();
        let reason = provider_reason(error);
        let delay = match self.busy.next(error.retry_after(), fraction) {
            Next::Wait(delay) => delay,
            Next::Asked(asked) => {
                return Ok(Some(Err(format!(
                    "{reason}: asked to wait {} s",
                    asked.as_secs()
                ))));
            }
            Next::Over => return Ok(Some(Err(reason))),
        };
        self.emit(Event::ProviderRetry {
            attempt,
            delay_ms: millis(delay),
            reason,
            provider_message: error.provider_message(),
            provider_code: error.provider_code(),
            fallback_problem: None,
        })
        .await?;
        self.watch().wait(self.runner.sleeper.sleep(delay)).await?;
        Ok(Some(Ok(())))
    }
}
