//! GW-I-550: a message the gateway accepted (202) goes out, or is said to have failed, when a write about its turn
//! fails once because the database's disk is full (SQLSTATE 53100); it is never left "being sent" for good. Found in a
//! real try on 21 Dec 2026: a message sent while the disk filled stayed `sending`, was listed as sent, never reached
//! the task, and kept its sandbox counted as busy, across a gateway restart too.
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, ErrorCode, Event, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A short `io_timeout`, so that a turn sent and never confirmed is looked at again after 6 s (`reclaim`'s bound).
const CONFIG: &str = "[limits]\nio_timeout=2\n";
/// As `CONFIG`, with a one-minute lifetime and a one-day idle window, so only the lifetime retires the sandbox.
const LIFETIME_CONFIG: &str =
    "[limits]\nio_timeout=2\n[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400\n";
/// Past `reclaim`'s 6 s bound and a busy backoff, with room to spare.
const SENT_AGAIN_WITHIN: Duration = Duration::from_secs(15);

/// The function both faults use: SQLSTATE 53100, as on a full disk, on the first try only. A sequence counts the tries
/// (it isn't rolled back with the failed transaction), so the database is "back" at once.
const FULL_ONCE: &str = "CREATE SEQUENCE gw_i_550_tries;
     CREATE FUNCTION gw_i_550_full() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
         IF nextval('gw_i_550_tries') = 1 THEN
             RAISE EXCEPTION 'could not extend file gw-i-550-made-up' USING ERRCODE = 'disk_full';
         END IF;
         RETURN NEW; END $$;";
/// The put-back of a turn the runtime refused: from being sent (or recorded as sent) back to waiting.
const PUT_BACK: &str = "CREATE TRIGGER gw_i_550_full BEFORE UPDATE ON idempotency FOR EACH ROW
     WHEN (OLD.execution_status IN ('sending', 'delivered') AND NEW.execution_status = 'queued')
     EXECUTE FUNCTION gw_i_550_full();";
/// The write after the hand-over that records the turn as sent (or back to waiting when it failed).
const WRITE_BACK: &str = "CREATE TRIGGER gw_i_550_full BEFORE UPDATE ON idempotency FOR EACH ROW
     WHEN (OLD.execution_status = 'sending' AND NEW.execution_status IN ('delivered', 'queued'))
     EXECUTE FUNCTION gw_i_550_full();";

/// Makes the `trigger`'s write fail once.
async fn fail_once(pool: &PgPool, trigger: &'static str) -> TestResult {
    sqlx::raw_sql(FULL_ONCE).execute(pool).await?;
    sqlx::raw_sql(trigger).execute(pool).await?;
    Ok(())
}

/// Waits until the one failing write has been tried.
async fn until_failed(pool: &PgPool) -> TestResult {
    tokio::time::timeout(support::DEADLINE, async {
        loop {
            let tried: bool = sqlx::query_scalar("SELECT is_called FROM gw_i_550_tries")
                .fetch_one(pool)
                .await?;
            if tried {
                return Ok::<_, sqlx::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await??;
    Ok(())
}

fn lifecycle(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

fn started(seq: u64, run: &str) -> Result<ServerFrame> {
    Ok(lifecycle(
        seq,
        Event::RunStarted {
            run_id: run.parse()?,
        },
    ))
}

fn completed(seq: u64, run: &str) -> Result<ServerFrame> {
    Ok(lifecycle(
        seq,
        Event::RunCompleted {
            run_id: run.parse()?,
        },
    ))
}

fn busy() -> ServerFrame {
    ServerFrame::Error {
        seq: None,
        code: ErrorCode::Busy,
        message: "a run is already active".into(),
        retryable: true,
        target: None,
    }
}

async fn send(f: &Fixture, cookie: &str, id: &str, key: &str, text: &str) -> TestResult {
    let response = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(key),
            &json!({"text": text}),
        )
        .await?;
    assert_eq!(response.status(), 202, "{key}");
    Ok(())
}

/// The held list as the person's page reads it: each message's text and state.
async fn listed(f: &Fixture, cookie: &str, id: &str) -> Result<Vec<(String, String)>> {
    let response = f
        .get(
            &format!("/api/v1/conversations/{id}/messages/queued"),
            cookie,
        )
        .await?;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await?;
    Ok(body["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .map(|item| {
            (
                item["text"].as_str().unwrap_or_default().to_owned(),
                item["state"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect())
}

async fn state_of(f: &Fixture, key: &str) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key = $1")
            .bind(key)
            .fetch_one(&f.pool)
            .await?,
    )
}

async fn user_turn(runtime: &mut support::runtime::Runtime) -> Result<String> {
    match runtime.action().await? {
        ClientFrame::UserMessage { text, .. } => Ok(text),
        other => Err(format!("expected a user turn, got {other:?}").into()),
    }
}

/// The next user turn within `within`, skipping anything else; None when none comes.
async fn next_turn(
    runtime: &mut support::runtime::Runtime,
    within: Duration,
) -> Result<Option<String>> {
    let until = tokio::time::Instant::now() + within;
    loop {
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        match runtime.try_action(left).await? {
            Some(ClientFrame::UserMessage { text, .. }) => return Ok(Some(text)),
            Some(_) => {}
            None => return Ok(None),
        }
    }
}

/// An idle task after one run, then two messages in a row, as in the real try: the first goes out, and so does the
/// second, before the runtime has journaled the first one's run. The runtime refuses the second as busy, and the
/// write that puts it back to wait fails once. Then the first one's run starts and ends: every lifecycle event is now
/// later than the second message's last write. Returns the task's id and its runtime.
async fn second_refused_and_put_back_fails(
    f: &Fixture,
    cookie: &str,
    owner: &tqa_gateway::User,
) -> Result<(String, support::runtime::Runtime)> {
    let created = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&created).await?;
    let id = created.id.to_string();
    runtime.send(&started(1, "run-1")?).await?;
    runtime.send(&completed(2, "run-1")?).await?;
    f.until_sequence(&created.id, 2).await?;
    send(f, cookie, &id, "first", "first, the tests").await?;
    assert_eq!(user_turn(&mut runtime).await?, "first, the tests");
    send(f, cookie, &id, "second", "then the docs").await?;
    assert_eq!(user_turn(&mut runtime).await?, "then the docs");
    fail_once(&f.pool, PUT_BACK).await?;
    runtime.send(&busy()).await?;
    until_failed(&f.pool).await?;
    runtime.send(&started(3, "run-2")?).await?;
    runtime.send(&completed(4, "run-2")?).await?;
    f.until_sequence(&created.id, 4).await?;
    Ok((id, runtime))
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_refused_turn_whose_put_back_fails_once_goes_out_again(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (id, mut runtime) = second_refused_and_put_back_fails(f, &cookie, &owner).await?;
        let again = next_turn(&mut runtime, SENT_AGAIN_WITHIN).await?;
        assert_eq!(
            again.as_deref(),
            Some("then the docs"),
            "the refused message never went out again; its record says {:?} and the person's list {:?}",
            state_of(f, "second").await?,
            listed(f, &cookie, &id).await?
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_refused_turn_whose_put_back_failed_goes_out_after_a_restart(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (id, runtime) = second_refused_and_put_back_fails(f, &cookie, &owner).await?;
        drop(runtime);
        f.restart().await?;
        let mut runtime = f.runtime_for(&id.parse()?).await?;
        let again = next_turn(&mut runtime, SENT_AGAIN_WITHIN).await?;
        assert_eq!(
            again.as_deref(),
            Some("then the docs"),
            "after a restart the refused message still never went out; its record says {:?} and the person's list {:?}",
            state_of(f, "second").await?,
            listed(f, &cookie, &id).await?
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_turn_whose_write_back_fails_once_is_recorded_and_frees_its_sandbox(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, LIFETIME_CONFIG, async |f| {
        // The lifetime is read from the fake clock, frozen from the start and moved on below.
        f.clock.freeze();
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        let id = created.id.to_string();
        runtime.send(&started(1, "run-1")?).await?;
        f.until_sequence(&created.id, 1).await?;
        // Held behind run-1; when it ends the turn goes out, and the write that records it as sent fails once.
        send(f, &cookie, &id, "held", "after that, the changelog").await?;
        fail_once(&f.pool, WRITE_BACK).await?;
        runtime.send(&completed(2, "run-1")?).await?;
        assert_eq!(user_turn(&mut runtime).await?, "after that, the changelog");
        until_failed(&f.pool).await?;
        // The runtime took the turn: it runs it, and the task is idle again.
        runtime.send(&started(3, "run-2")?).await?;
        runtime.send(&completed(4, "run-2")?).await?;
        f.until_sequence(&created.id, 4).await?;
        assert_eq!(
            listed(f, &cookie, &id).await?,
            vec![("after that, the changelog".to_owned(), "sent".to_owned())],
            "the person reads it as sent"
        );
        // Past the lifetime, an idle sandbox goes; a turn left "being sent" kept it, as in flight, for good.
        let retired = tokio::time::timeout(support::DEADLINE, async {
            while f.backend.destroys.load(Ordering::SeqCst) == 0 {
                f.clock.advance(Duration::from_mins(1));
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        if retired.is_err() {
            return Err(format!(
                "the idle sandbox stayed past its lifetime, kept for a turn whose record says {:?}",
                state_of(f, "held").await?
            )
            .into());
        }
        assert_ne!(
            state_of(f, "held").await?,
            "sending",
            "never left being sent"
        );
        Ok(())
    })
    .await
}
