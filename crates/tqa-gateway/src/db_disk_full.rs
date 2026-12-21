//! The disk-full mark (the database-stops design, D5): when the database last said its disk is full, so a
//! `store_unavailable` answer can say so while it is likely still true.
//!
//! Written limits: the mark lives in the process, so a gateway restart forgets it; it is set only by errors that pass
//! through `From<sqlx::Error>` (sign-in, `/auth/me`, the task's read, the sweeps and plain `/readyz` do; a store error
//! mapped without it doesn't); and a full disk that never sent SQLSTATE 53100 to the gateway reads as `unreachable`.
use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::time::Instant;

/// `PostgreSQL`'s `disk_full`: a write on a full disk, and the connect-time FATAL "could not write init file".
const DISK_FULL: &str = "53100";

/// How long after the last disk-full error answers say `disk_full`, and the least time between two warnings.
pub(crate) const MARK_FOR: Duration = Duration::from_mins(10);

/// The process's mark, set where every database error is reported (`crate::db::report`).
pub(crate) static MARK: DiskFull = DiskFull::new();

#[derive(Debug, Default)]
pub(crate) struct DiskFull {
    /// The last disk-full error, and the last warning about one.
    at: Mutex<Option<(Instant, Instant)>>,
}

impl DiskFull {
    pub(crate) const fn new() -> Self {
        Self {
            at: Mutex::new(None),
        }
    }

    /// Notes `error` when it says the disk is full.
    pub(crate) fn note_error(&self, error: &sqlx::Error, now: Instant) {
        let full = error
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .is_some_and(|code| code == DISK_FULL);
        if full {
            self.note(now);
        }
    }

    /// A disk-full error now: warns once when they begin, then at most once per [`MARK_FOR`].
    pub(crate) fn note(&self, now: Instant) {
        let mut at = self.at.lock().unwrap_or_else(PoisonError::into_inner);
        let warned = match *at {
            Some((_, warned)) if now.saturating_duration_since(warned) < MARK_FOR => warned,
            _ => {
                tracing::warn!(
                    sqlstate = DISK_FULL,
                    "the database reported that its disk is full: free space on its disk; it starts again by itself"
                );
                now
            }
        };
        *at = Some((now, warned));
    }

    /// Whether the last disk-full error is younger than [`MARK_FOR`].
    pub(crate) fn recent(&self, now: Instant) -> bool {
        self.at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|(last, _)| now.saturating_duration_since(last) < MARK_FOR)
    }
}

#[cfg(test)]
#[path = "db_disk_full_tests.rs"]
mod tests;
