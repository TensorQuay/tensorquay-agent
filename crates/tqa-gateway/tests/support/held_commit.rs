//! Holds the gateway's appends at their commit, so that a test acts while one is being stored.
use super::support::TestResult;
use sqlx::PgPool;
use std::time::{Duration, Instant};

/// The advisory lock a held commit waits for.
const COMMIT_LOCK: i64 = 4_290_429;

/// Makes every commit that inserted an event wait for [`COMMIT_LOCK`] while another session holds it.
pub async fn stall_commits_on_the_lock(pool: &PgPool) -> TestResult {
    // The key is COMMIT_LOCK's (a literal: sqlx takes no formatted statement).
    sqlx::query(
        "CREATE FUNCTION held_commit_wait() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_advisory_xact_lock_shared(4290429); RETURN NULL; END $$",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "CREATE CONSTRAINT TRIGGER held_commit_wait AFTER INSERT ON events DEFERRABLE INITIALLY DEFERRED \
         FOR EACH ROW EXECUTE FUNCTION held_commit_wait()",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Takes [`COMMIT_LOCK`] on a connection of its own and keeps it until the connection is told to let go.
pub async fn hold_commits(
    pool: &PgPool,
) -> Result<
    (
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<Result<(), sqlx::Error>>,
    ),
    Box<dyn std::error::Error>,
> {
    let mut connection = pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(COMMIT_LOCK)
        .execute(&mut *connection)
        .await?;
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let held = tokio::spawn(async move {
        let _ = released.await;
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(COMMIT_LOCK)
            .execute(&mut *connection)
            .await?;
        Ok(())
    });
    Ok((release, held))
}

/// Waits until a commit is held on [`COMMIT_LOCK`]: the append's COMMIT has reached the database.
pub async fn until_a_commit_waits(pool: &PgPool) -> TestResult {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND NOT granted",
        )
        .fetch_one(pool)
        .await?;
        if waiting > 0 {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("the append's commit never reached the lock".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
