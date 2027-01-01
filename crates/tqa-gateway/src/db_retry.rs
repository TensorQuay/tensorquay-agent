//! A transaction the database ended to let another go on is played again, whole (GW-I-855, GW-U-394). `PostgreSQL`
//! breaks a deadlock by ending one of its transactions, and nothing of that one is kept, so a second try can't count
//! anything twice. Every other failure is the caller's at once: after a lost connection, for example, nobody knows
//! whether the commit arrived.
use crate::GatewayError;
use rand::TryRngCore;
use std::{cell::Cell, future::Future, time::Duration};

/// How often the transaction is played, the first time included.
const TRIES: u32 = 3;

/// The pause before the second try is between half and all of this; before the third, of four times as much.
const PAUSE: Duration = Duration::from_millis(50);

tokio::task_local! {
    /// Whether the try running now met such an end. `GatewayError` keeps no database state, so it is noted here.
    static ENDED: Cell<bool>;
}

/// Notes a database error of the running try; outside [`again`] it does nothing. Called by `crate::db::report`.
pub(crate) fn note(error: &sqlx::Error) {
    let code = error
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code);
    // serialization_failure, deadlock_detected
    if matches!(code.as_deref(), Some("40001" | "40P01")) {
        // Outside a try there is nobody to tell.
        let _ = ENDED.try_with(|ended| ended.set(true));
    }
}

/// Plays `transaction` until it ends well, fails for another reason, or was ended [`TRIES`] times. It must hold one
/// whole transaction and nothing else. The caller bounds the whole.
pub(crate) async fn again<T, F>(mut transaction: impl FnMut() -> F) -> Result<T, GatewayError>
where
    F: Future<Output = Result<T, GatewayError>>,
{
    let mut tries = 1;
    loop {
        let (result, ended) = ENDED
            .scope(Cell::new(false), async {
                let result = transaction().await;
                (result, ENDED.with(Cell::get))
            })
            .await;
        if result.is_ok() || !ended || tries >= TRIES {
            return result;
        }
        tokio::time::sleep(pause(tries)).await;
        tries += 1;
    }
}

/// The pause after try number `tries`: longer each time, and uneven, so two that met don't meet again in step.
fn pause(tries: u32) -> Duration {
    let most = PAUSE * 4_u32.pow(tries.saturating_sub(1));
    // Without the system's randomness the pause is merely even.
    let part = rand::rngs::OsRng.try_next_u32().unwrap_or(0) % 1_000;
    most / 2 + most / 2 * part / 1_000
}

#[cfg(test)]
#[path = "db_retry_tests.rs"]
mod tests;
