//! GW-I-467: a message the gateway stored starts its agent, also when its sender went away while it was being stored.
//! The gateway stores a message and then tells the task's worker. A sender whose connection ended in between (a closed
//! tab, a phone that left the Wi-Fi) cut off the second half: the message stood in the task and nobody began on it. A
//! deferred trigger holds the commit itself until the sender is gone, as a busy disk does.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::Agent;
use serde_json::json;
use sqlx::PgPool;
use std::time::{Duration, Instant};
use support::{Fixture, TestResult};
use tqa_types::ClientFrame;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How long after it was stored a message may wait for its agent, with a free place.
const STARTS: Duration = Duration::from_secs(5);

/// Makes every commit that stored an accepted action wait while another session holds the lock.
async fn stall_commits(pool: &PgPool) -> TestResult {
    sqlx::query(
        "CREATE FUNCTION gw_i_467_wait() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_advisory_xact_lock_shared(4290467); RETURN NULL; END $$",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "CREATE CONSTRAINT TRIGGER gw_i_467_wait AFTER INSERT ON idempotency DEFERRABLE INITIALLY DEFERRED \
         FOR EACH ROW EXECUTE FUNCTION gw_i_467_wait()",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn until_a_commit_waits(pool: &PgPool) -> TestResult {
    let deadline = Instant::now() + support::liveness();
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND NOT granted AND objid = 4290467 \
             AND database = (SELECT oid FROM pg_database WHERE datname = current_database())",
        )
        .fetch_one(pool)
        .await?;
        if waiting > 0 {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("the message's commit never reached the lock".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Sends `body` to the task's `route` while its commit is held; with `leaves`, the sender goes away before it is let go.
async fn send(
    f: &Fixture,
    cookie: &str,
    to: (&Agent, &str),
    body: serde_json::Value,
    leaves: bool,
) -> TestResult {
    let (agent, route) = to;
    let before = stored(f, agent).await?;
    let mut lock = f.pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock(4290467)")
        .execute(&mut *lock)
        .await?;
    let request = f
        .client
        .post(f.url(&format!("/api/v1/conversations/{}/{route}", agent.id)))
        .header("origin", f.origin())
        .header("cookie", cookie)
        .header("idempotency-key", uuid::Uuid::now_v7().to_string())
        .json(&body);
    let sender = tokio::spawn(request.send());
    until_a_commit_waits(&f.pool).await?;
    assert!(!sender.is_finished(), "the sender still waits");
    if leaves {
        sender.abort();
        // The gateway learns that its sender is gone while the commit is still held.
        tokio::time::sleep(Duration::from_millis(500)).await;
        sqlx::query("SELECT pg_advisory_unlock(4290467)")
            .execute(&mut *lock)
            .await?;
    } else {
        sqlx::query("SELECT pg_advisory_unlock(4290467)")
            .execute(&mut *lock)
            .await?;
        assert_eq!(sender.await??.status(), 202);
    }
    let deadline = Instant::now() + support::liveness();
    while stored(f, agent).await? == before {
        assert!(Instant::now() < deadline, "what was sent was never stored");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

/// The accepted actions of the task, whatever became of them.
async fn stored(f: &Fixture, agent: &Agent) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM idempotency WHERE conversation_id = $1")
            .bind(agent.uuid)
            .fetch_one(&f.pool)
            .await?,
    )
}

fn text(words: &str) -> serde_json::Value {
    json!({"text": words})
}

/// The next message the agent gets within [`STARTS`]: its text.
async fn told(f: &Fixture, agent: &mut Agent) -> Result<Option<String>> {
    match agent.next(f, STARTS).await? {
        None => Ok(None),
        Some(ClientFrame::UserMessage { text, .. }) => Ok(Some(text)),
        Some(other) => Err(format!("not a message: {other:?}").into()),
    }
}

async fn first_message(pool: PgPool, leaves: bool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agent = Agent::new(f, owner.id, "Orders").await?;
        stall_commits(&f.pool).await?;
        send(
            f,
            &cookie,
            (&agent, "messages"),
            text("Any new orders?"),
            leaves,
        )
        .await?;
        assert_eq!(
            told(f, &mut agent).await?.as_deref(),
            Some("Any new orders?"),
            "the message is stored and nobody begins on it"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-467
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_467_a_first_message_starts_its_agent_though_its_sender_left(
    pool: PgPool,
) -> TestResult {
    first_message(pool, true).await
}

// TEST: GW-I-467 (the control: the same held commit, and a sender who stays)
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_467_a_first_message_starts_its_agent_when_its_sender_stays(
    pool: PgPool,
) -> TestResult {
    first_message(pool, false).await
}

// TEST: GW-I-467
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_467_a_message_to_an_agent_at_rest_reaches_it_though_its_sender_left(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agent = Agent::new(f, owner.id, "Orders").await?;
        let path = format!("/api/v1/conversations/{}/messages", agent.id);
        let first = f
            .action(&path, &cookie, Some("first"), &text("Good morning."))
            .await?;
        assert_eq!(first.status(), 202);
        assert_eq!(told(f, &mut agent).await?.as_deref(), Some("Good morning."));
        agent.start(f).await?;
        agent.end(f).await?;
        stall_commits(&f.pool).await?;
        send(
            f,
            &cookie,
            (&agent, "messages"),
            text("Any new orders?"),
            true,
        )
        .await?;
        assert_eq!(
            told(f, &mut agent).await?.as_deref(),
            Some("Any new orders?"),
            "the message is stored and its agent never gets it"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-467
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_467_a_stop_reaches_its_agent_though_its_sender_left(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agent = Agent::new(f, owner.id, "Orders").await?;
        let path = format!("/api/v1/conversations/{}/messages", agent.id);
        let first = f
            .action(&path, &cookie, Some("first"), &text("Count the stock."))
            .await?;
        assert_eq!(first.status(), 202);
        assert_eq!(
            told(f, &mut agent).await?.as_deref(),
            Some("Count the stock.")
        );
        agent.start(f).await?;
        stall_commits(&f.pool).await?;
        send(f, &cookie, (&agent, "runs/r-1/cancel"), json!({}), true).await?;
        let next = agent.next(f, STARTS).await?;
        assert!(
            matches!(next, Some(ClientFrame::RunCancel { .. })),
            "the agent works on although Stop is stored: {next:?}"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-467
/// A file request starts the task's sandbox too; one that left right after its place was given leaves no work behind.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_467_a_place_with_no_work_gets_its_worker_after_a_while(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let left = Agent::new(f, owner.id, "Prices").await?;
        let just_now = Agent::new(f, owner.id, "Orders").await?;
        for (agent, seconds) in [(&left, 11.0), (&just_now, 0.0)] {
            sqlx::query(
                "INSERT INTO sandbox_instances (conversation_id,idle_seconds,max_lifetime_seconds,created_at) \
                 VALUES ($1,600,28800,CURRENT_TIMESTAMP-make_interval(secs=>$2))",
            )
            .bind(agent.uuid)
            .bind(seconds)
            .execute(&f.pool)
            .await?;
        }
        assert!(
            channel_agent::created(f, &left.id, STARTS).await,
            "its place stays taken and nobody begins on it"
        );
        assert!(
            f.backend.created(&just_now.id).is_none(),
            "a place given just now is left to whoever took it"
        );
        Ok(())
    }))
    .await
}
