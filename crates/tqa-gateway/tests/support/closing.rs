//! A sandbox's closing held at one moment: decided by the worker, which waits for the task's row to make it so.
use std::time::Duration;

use uuid::Uuid;

use crate::support::{Fixture, TestResult, liveness};

/// Runs `set` on `task`'s row (`$1` its id, `$2` true) in a transaction that keeps it, then `begin`, which leads to the
/// closing of `task`'s sandbox. Once that closing waits for the row, runs `meanwhile` and lets go. Returns when the
/// closing has been decided, with the sandbox's phase.
pub async fn while_closing(
    f: &Fixture,
    task: &tqa_types::ConversationId,
    set: &'static str,
    begin: impl AsyncFnOnce() -> TestResult,
    meanwhile: impl AsyncFnOnce() -> TestResult,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let id = Uuid::parse_str(task.as_str())?;
    let mut held = f.pool.begin().await?;
    sqlx::query(set)
        .bind(id)
        .bind(true)
        .execute(&mut *held)
        .await?;
    begin().await?;
    let found = tokio::time::timeout(liveness(), async {
        for look in 1.. {
            let closing: Option<(i32, String)> = sqlx::query_as(
                "SELECT pid, xact_start::text FROM pg_stat_activity WHERE datname = current_database() \
                 AND wait_event_type = 'Lock' AND query = 'SELECT id FROM conversations WHERE id=$1 FOR UPDATE'",
            )
            .fetch_optional(&f.pool)
            .await?;
            if let Some(closing) = closing {
                return Ok::<_, sqlx::Error>(closing);
            }
            if look % 40 == 0 {
                f.clock.moves_on();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Err(sqlx::Error::RowNotFound)
    })
    .await;
    let Ok(found) = found else {
        let others: Vec<String> = sqlx::query_scalar(
            "SELECT query FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_all(&f.pool)
        .await?;
        return Err(format!("no closing waited for the task's row; these wait: {others:?}").into());
    };
    let (pid, started) = found?;
    meanwhile().await?;
    held.commit().await?;
    tokio::time::timeout(liveness(), async {
        while sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE pid = $1 AND xact_start::text = $2)",
        )
        .bind(pid)
        .bind(&started)
        .fetch_one(&f.pool)
        .await?
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, sqlx::Error>(())
    })
    .await
    .map_err(|_| "the closing never ended")??;
    Ok(
        sqlx::query_scalar("SELECT phase FROM sandbox_instances WHERE conversation_id=$1")
            .bind(id)
            .fetch_optional(&f.pool)
            .await?,
    )
}
