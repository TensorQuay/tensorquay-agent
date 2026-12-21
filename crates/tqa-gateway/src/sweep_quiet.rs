//! The sweeps' warnings (the database-stops design, D8): a sweep that fails because the database can't be reached says
//! so once when the failures begin, then at most once every [`SAY_EVERY`], and once when it works again. It said so
//! every 5 s, about 17,000 lines a day. Any other failure is said each time, as before.
use crate::GatewayError;
use std::time::Duration;
use tokio::time::Instant;

/// The least time between two warnings about the same run of failures.
pub(crate) const SAY_EVERY: Duration = Duration::from_mins(10);

/// What [`Quiet::note`] logged.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Said {
    Nothing,
    /// The database can't be reached, and wasn't failing before.
    Began,
    /// Still failing, [`SAY_EVERY`] after the last warning.
    Still {
        failures: u64,
    },
    /// It works again after these failures.
    Back {
        failures: u64,
    },
    /// Another failure, with its code.
    Failed(&'static str),
}

/// One sweep's run of failures.
#[derive(Debug)]
pub(crate) struct Quiet {
    what: &'static str,
    /// Failures since the database went, and the last warning about them.
    failing: Option<(u64, Instant)>,
}

impl Quiet {
    pub(crate) const fn new(what: &'static str) -> Self {
        Self {
            what,
            failing: None,
        }
    }

    /// Logs a sweep's outcome at `now`, as the rules above say, and answers what it logged.
    pub(crate) fn note<T>(&mut self, outcome: &Result<T, GatewayError>, now: Instant) -> Said {
        let what = self.what;
        match (outcome, self.failing) {
            (Ok(_), None) => Said::Nothing,
            (Ok(_), Some((failures, _))) => {
                self.failing = None;
                tracing::info!(failures, "{what} works again: the database answers");
                Said::Back { failures }
            }
            (Err(GatewayError::StoreUnavailable), None) => {
                self.failing = Some((1, now));
                tracing::warn!(
                    code = "store_unavailable",
                    "{what} failed: the database can't be reached (said again at most every 10 minutes)"
                );
                Said::Began
            }
            (Err(GatewayError::StoreUnavailable), Some((failures, said))) => {
                let failures = failures + 1;
                if now.saturating_duration_since(said) < SAY_EVERY {
                    self.failing = Some((failures, said));
                    return Said::Nothing;
                }
                self.failing = Some((failures, now));
                tracing::warn!(
                    code = "store_unavailable",
                    failures,
                    "{what} still fails: the database can't be reached"
                );
                Said::Still { failures }
            }
            (Err(error), _) => {
                let code = error.code();
                tracing::warn!(code, "{what} failed");
                Said::Failed(code)
            }
        }
    }
}

#[cfg(test)]
#[path = "sweep_quiet_tests.rs"]
mod tests;
