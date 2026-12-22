//! Two requests in the same instant, in an order the test chooses: one is kept waiting on a lock of the test's own while
//! the other goes on. Nothing here waits for a guessed time.
#![allow(
    dead_code,
    reason = "the test files that use it each use their own share"
)]
use super::support::{TestResult, liveness};
use sqlx::{PgPool, Postgres, Transaction};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tqa_types::ConversationId;

/// The advisory lock a held turn's commit waits for; the trigger below names it as a literal.
const TURN_LOCK: i64 = 4_610_444;

/// How long a second request has to either finish or come to wait for the first, before the first may go on.
const SETTLES: Duration = Duration::from_secs(2);

/// Holds the task's row, which every message to it takes first, until the transaction ends.
pub async fn hold_task(
    pool: &PgPool,
    id: &ConversationId,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut held = pool.begin().await?;
    sqlx::query("SELECT state FROM conversations WHERE id = $1::uuid FOR UPDATE")
        .bind(id.as_str())
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// Holds the person's sign-ins. Switching them off has their account's row by then, and waits here in the middle of its
/// transaction.
pub async fn hold_sign_ins(
    pool: &PgPool,
    person: uuid::Uuid,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut held = pool.begin().await?;
    sqlx::query("SELECT user_id FROM sessions WHERE user_id = $1 FOR UPDATE")
        .bind(person)
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// From now on the commit that stores a turn waits until the transaction ends: the turn is in, and nobody sees it yet.
pub async fn hold_stored_turns(
    pool: &PgPool,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    sqlx::query(
        "CREATE FUNCTION same_instant_wait() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_advisory_xact_lock_shared(4610444); RETURN NULL; END $$",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "CREATE CONSTRAINT TRIGGER same_instant_wait AFTER INSERT ON idempotency DEFERRABLE INITIALLY DEFERRED \
         FOR EACH ROW WHEN (NEW.queued_frame IS NOT NULL) EXECUTE FUNCTION same_instant_wait()",
    )
    .execute(pool)
    .await?;
    let mut held = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(TURN_LOCK)
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// The lock that gives out the places (`SandboxManager::admit`).
const PLACES: i64 = 74_271_012;

/// Holds the lock of the places, so that whatever asks for one waits until the transaction ends.
pub async fn hold_places(pool: &PgPool) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut held = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(PLACES)
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// Waits until a message or a sandbox's start waits for its place. It has the task's row by then, which the passes that
/// only look for work don't take.
pub async fn until_a_task_waits_for_its_place(pool: &PgPool) -> TestResult {
    let started = Instant::now();
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_locks w JOIN pg_locks r ON r.pid = w.pid WHERE w.locktype = 'advisory' \
         AND NOT w.granted AND r.database = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND r.relation = 'conversations'::regclass AND r.mode = 'RowShareLock' AND r.granted)",
    )
    .fetch_one(pool)
    .await?
    {
        if started.elapsed() > liveness() {
            return Err("no task came to wait for its place".into());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

/// The message being stored has its place and waits at its commit (`stored`, from [`hold_stored_turns`]). Lets it go and
/// takes the lock of the places right behind it, so that the start of its sandbox waits there: it has asked whether the
/// task may run, and hasn't made anything.
pub async fn hold_start(
    pool: &PgPool,
    stored: Transaction<'static, Postgres>,
) -> Result<Transaction<'static, Postgres>, Box<dyn std::error::Error>> {
    until_waiting(pool, 1).await?;
    let mut places = pool.begin().await?;
    let (taken, let_go) = tokio::join!(
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(PLACES)
            .execute(&mut *places),
        async {
            until_waiting(pool, 2).await?;
            stored.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        }
    );
    taken?;
    let_go?;
    until_a_task_waits_for_its_place(pool).await?;
    Ok(places)
}

/// How many of the gateway's statements wait for a lock now.
async fn waiting(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'",
    )
    .fetch_one(pool)
    .await
}

/// Waits until `count` statements wait for a lock.
pub async fn until_waiting(pool: &PgPool, count: i64) -> TestResult {
    let started = Instant::now();
    while waiting(pool).await? < count {
        if started.elapsed() > liveness() {
            return Err(format!("{count} statements never came to wait for a lock").into());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

/// Waits until a statement like `pattern` waits for a lock.
pub async fn until_this_waits(pool: &PgPool, pattern: &str) -> TestResult {
    until_lock_waits(pool, pattern, true).await
}

/// Waits until a statement other than those like `pattern` waits for a lock.
pub async fn until_another_waits(pool: &PgPool, pattern: &str) -> TestResult {
    until_lock_waits(pool, pattern, false).await
}

async fn until_lock_waits(pool: &PgPool, pattern: &str, like: bool) -> TestResult {
    let started = Instant::now();
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock' AND (query LIKE $1) = $2)",
    )
    .bind(pattern)
    .bind(like)
    .fetch_one(pool)
    .await?
    {
        if started.elapsed() > liveness() {
            let which = if like { "like" } else { "other than" };
            return Err(format!("no statement {which} {pattern:?} came to wait for a lock").into());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

/// Waits until the second request is `done`, or `count` statements wait, or it had [`SETTLES`] for either.
pub async fn until_done_or_waiting(pool: &PgPool, done: &AtomicBool, count: i64) -> TestResult {
    let started = Instant::now();
    while !done.load(Ordering::SeqCst)
        && waiting(pool).await? < count
        && started.elapsed() < SETTLES
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

/// A pool of the test's own, beside the gateway's: a hold of the test's and its looks at what waits never take the
/// connections the requests and the gateway's sweeps wait in (a shared pool ran dry, and a look timed out).
pub async fn side_pool(f: &super::support::Fixture) -> Result<PgPool, sqlx::Error> {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*f.pool.connect_options()).clone())
        .await
}

/// Waits until a statement like one of `patterns` waits for a lock: the same request's statement before and after a
/// change, so a test's wait holds on both.
pub async fn until_one_waits(pool: &PgPool, patterns: &[&str]) -> TestResult {
    let started = Instant::now();
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock' AND query LIKE ANY ($1))",
    )
    .bind(patterns)
    .fetch_one(pool)
    .await?
    {
        if started.elapsed() > liveness() {
            return Err(
                format!("no statement like one of {patterns:?} came to wait for a lock").into(),
            );
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}
