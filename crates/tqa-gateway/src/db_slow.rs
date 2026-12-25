//! The slow mark: when the database last ended a statement for taking too long, or for waiting too long for a row. It runs
//! and answers then, so a `store_unavailable` of that moment, also one for want of a free connection, says `slow` instead of
//! `unreachable` (GW-U-306). In the process's memory, as the disk-full mark beside it.
use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::time::Instant;

/// `lock_not_available` (`lock_timeout`) and `query_canceled` (`statement_timeout`): the server's own bounds, which every
/// connection of the gateway sets.
const TOO_LONG: [&str; 2] = ["55P03", "57014"];

/// How long after such an end answers say `slow`: the time a statement gets, so while others like it still wait.
pub(crate) const MARK_FOR: Duration = Duration::from_secs(10);

/// The process's mark, set where every database error is reported (`crate::db::report`).
pub(crate) static MARK: Slow = Slow::new();

#[derive(Debug, Default)]
pub(crate) struct Slow {
    at: Mutex<Option<Instant>>,
}

impl Slow {
    pub(crate) const fn new() -> Self {
        Self {
            at: Mutex::new(None),
        }
    }

    /// Notes `error`: a statement ended for its time sets the mark, a broken or refused connection takes it away. Any
    /// other says nothing about it.
    pub(crate) fn note_error(&self, error: &sqlx::Error, now: Instant) {
        let mark = match error {
            sqlx::Error::Database(database)
                if database
                    .code()
                    .is_some_and(|code| TOO_LONG.contains(&code.as_ref())) =>
            {
                Some(now)
            }
            sqlx::Error::Io(_) | sqlx::Error::Tls(_) => None,
            _ => return,
        };
        *self.at.lock().unwrap_or_else(PoisonError::into_inner) = mark;
    }

    /// Whether the last such end is younger than [`MARK_FOR`].
    pub(crate) fn recent(&self, now: Instant) -> bool {
        self.at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|last| now.saturating_duration_since(last) < MARK_FOR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // TEST: GW-U-306
    #[test]
    fn gw_u_306_the_mark_lasts_ten_seconds_and_goes_with_the_connection() {
        let (mark, start) = (Slow::default(), Instant::now());
        mark.note_error(&sqlx::Error::PoolTimedOut, start);
        assert!(
            !mark.recent(start),
            "no connection left alone may be either"
        );
        *mark.at.lock().unwrap_or_else(PoisonError::into_inner) = Some(start);
        assert!(mark.recent(start + MARK_FOR - Duration::from_millis(1)));
        assert!(!mark.recent(start + MARK_FOR));
        let refused = sqlx::Error::Io(std::io::ErrorKind::ConnectionRefused.into());
        mark.note_error(&refused, start);
        assert!(!mark.recent(start));
    }
}
