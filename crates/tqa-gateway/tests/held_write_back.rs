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
use support::{Fixture, TestResult, workspace_link as link};
use tqa_sandbox::SandboxBackend;
use tqa_types::{ClientFrame, ErrorCode, Event, ServerFrame, WorkspaceOp};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A short `io_timeout`, so that a turn sent and never confirmed is looked at again after 6 s (`reclaim`'s bound).
const CONFIG: &str = "[limits]\nio_timeout=2\n";
/// As `CONFIG`, with a one-minute lifetime and a one-day idle window, so only the lifetime retires the sandbox.
const LIFETIME_CONFIG: &str =
    "[limits]\nio_timeout=2\n[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400\n";
/// Half of `reclaim`'s 6 s bound: how long after the link was ready a turn is sent, so that the two never fall together.
const BETWEEN_LOOKS: Duration = Duration::from_secs(3);
/// Past `reclaim`'s 6 s bound and a busy backoff, with room to spare.
const SENT_AGAIN_WITHIN: Duration = Duration::from_secs(15);

/// The function the faults use: SQLSTATE 53100, as on a full disk, on the first try only. A sequence counts the tries
/// (it isn't rolled back with the failed transaction), so the database is "back" at once.
const FULL_ONCE: &str = "CREATE SEQUENCE gw_i_550_tries;
     CREATE FUNCTION gw_i_550_full() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
         IF nextval('gw_i_550_tries') = 1 THEN
             RAISE EXCEPTION 'could not extend file gw-i-550-made-up' USING ERRCODE = 'disk_full';
         END IF;
         RETURN NEW; END $$;";
/// As `FULL_ONCE`, failing the first two tries.
const FULL_TWICE: &str = "CREATE SEQUENCE gw_i_550_tries;
     CREATE FUNCTION gw_i_550_full() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
         IF nextval('gw_i_550_tries') <= 2 THEN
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
/// Only the write that puts a turn back to waiting when its hand-over failed.
const WRITE_BACK_QUEUED: &str =
    "CREATE TRIGGER gw_i_550_full BEFORE UPDATE ON idempotency FOR EACH ROW
     WHEN (OLD.execution_status = 'sending' AND NEW.execution_status = 'queued')
     EXECUTE FUNCTION gw_i_550_full();";
/// The first claim of a turn takes 1 s, counted, within `io_timeout` (2 s), so that its link can go in between and the
/// hand-over fails.
const SLOW_CLAIM: &str = "CREATE SEQUENCE gw_i_550_claims;
     CREATE FUNCTION gw_i_550_slow() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
         IF nextval('gw_i_550_claims') = 1 THEN PERFORM pg_sleep(1); END IF;
         RETURN NEW; END $$;
     CREATE TRIGGER gw_i_550_slow BEFORE UPDATE ON idempotency FOR EACH ROW
         WHEN (OLD.execution_status = 'queued' AND NEW.execution_status = 'sending')
         EXECUTE FUNCTION gw_i_550_slow();";
/// The same past `io_timeout`: the claim itself runs out of time.
const LATE_CLAIM: &str = "CREATE SEQUENCE gw_i_550_claims;
     CREATE FUNCTION gw_i_550_slow() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
         IF nextval('gw_i_550_claims') = 1 THEN PERFORM pg_sleep(3); END IF;
         RETURN NEW; END $$;
     CREATE TRIGGER gw_i_550_slow BEFORE UPDATE ON idempotency FOR EACH ROW
         WHEN (OLD.execution_status = 'queued' AND NEW.execution_status = 'sending')
         EXECUTE FUNCTION gw_i_550_slow();";

/// Makes the `trigger`'s write fail as `function` says.
async fn fail(pool: &PgPool, function: &'static str, trigger: &'static str) -> TestResult {
    sqlx::raw_sql(function).execute(pool).await?;
    sqlx::raw_sql(trigger).execute(pool).await?;
    Ok(())
}

/// Makes the `trigger`'s write fail once.
async fn fail_once(pool: &PgPool, trigger: &'static str) -> TestResult {
    fail(pool, FULL_ONCE, trigger).await
}

/// Waits until `sequence` has counted `tries`.
async fn until_counted(pool: &PgPool, sequence: &str, tries: i64) -> TestResult {
    let query = match sequence {
        "claims" => "SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM gw_i_550_claims",
        _ => "SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM gw_i_550_tries",
    };
    tokio::time::timeout(support::liveness(), async {
        loop {
            let counted: i64 = sqlx::query_scalar(query).fetch_one(pool).await?;
            if counted >= tries {
                return Ok::<_, sqlx::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| format!("the write counted in gw_i_550_{sequence} was never tried"))??;
    Ok(())
}

/// Waits until the one failing write has been tried.
async fn until_failed(pool: &PgPool) -> TestResult {
    until_counted(pool, "tries", 1).await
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
        cause: None,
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

/// An idle task after one run, then two messages in a row, as in the real try: the first goes out and is never
/// answered, so the second goes once the first's bound (3 x `io_timeout`) has passed, still before the runtime has
/// journaled the first one's run. The runtime refuses the second as busy, and the write that puts it back to wait fails
/// once. Then the first one's run starts and ends: every lifecycle event is now
/// later than the second message's last write. Returns the task's id and its runtime.
///
/// `reclaim` looks once in 6 s, first 6 s after the link was ready. A look at the very moment the first's bound passes
/// puts the first back, and both go out as one turn: right, but not what is tried here. A first sent just after the link
/// was ready met that look when a pass came late (a loaded machine, 26 Dec 2026), so it is sent between two looks.
async fn second_refused_and_put_back_fails(
    f: &Fixture,
    cookie: &str,
    owner: &tqa_gateway::User,
    function: &'static str,
) -> Result<(String, support::runtime::Runtime)> {
    let created = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&created).await?;
    let id = created.id.to_string();
    runtime.send(&started(1, "run-1")?).await?;
    runtime.send(&completed(2, "run-1")?).await?;
    f.until_sequence(&created.id, 2).await?;
    tokio::time::sleep(BETWEEN_LOOKS).await;
    send(f, cookie, &id, "first", "first, the tests").await?;
    assert_eq!(user_turn(&mut runtime).await?, "first, the tests");
    send(f, cookie, &id, "second", "then the docs").await?;
    assert_eq!(user_turn(&mut runtime).await?, "then the docs");
    fail(&f.pool, function, PUT_BACK).await?;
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
        let (id, mut runtime) = second_refused_and_put_back_fails(f, &cookie, &owner, FULL_ONCE).await?;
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
        let (id, runtime) = second_refused_and_put_back_fails(f, &cookie, &owner, FULL_ONCE).await?;
        // The database is back: the put-back is tried again and stored before the restart. (A restart before that
        // try, with the refusal only in memory, can't be healed until the runtime names the turns it took.)
        let written = "SELECT updated_at::text FROM idempotency WHERE key = 'second'";
        let before: String = sqlx::query_scalar(written).fetch_one(&f.pool).await?;
        let stored = tokio::time::timeout(SENT_AGAIN_WITHIN, async {
            loop {
                let now: String = sqlx::query_scalar(written).fetch_one(&f.pool).await?;
                if now != before {
                    return Ok::<_, Box<dyn std::error::Error>>(());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            matches!(stored, Ok(Ok(()))),
            "the failed put-back was never tried again; its record says {:?}",
            state_of(f, "second").await?
        );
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
        let retired = tokio::time::timeout(support::liveness(), async {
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

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_put_back_that_fails_twice_goes_out_once(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (id, mut runtime) =
            second_refused_and_put_back_fails(f, &cookie, &owner, FULL_TWICE).await?;
        let again = next_turn(&mut runtime, SENT_AGAIN_WITHIN).await?;
        assert_eq!(
            again.as_deref(),
            Some("then the docs"),
            "the refused message never went out again; its record says {:?}",
            state_of(f, "second").await?
        );
        // Taken this time: a put-back tried again after its failures never puts it back, or sends it, a second time.
        runtime.send(&started(5, "run-3")?).await?;
        runtime.send(&completed(6, "run-3")?).await?;
        f.until_sequence(&id.parse()?, 6).await?;
        assert_eq!(
            next_turn(&mut runtime, Duration::from_secs(8)).await?,
            None,
            "sent once more, not twice"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_hand_over_that_fails_and_whose_write_back_fails_goes_out_later(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let runtime = f.runtime(&created).await?;
        let id = created.id.to_string();
        let mut runtime = runtime;
        runtime.send(&started(1, "run-1")?).await?;
        f.until_sequence(&created.id, 1).await?;
        send(f, &cookie, &id, "held", "once the link is back").await?;
        sqlx::raw_sql(SLOW_CLAIM).execute(&f.pool).await?;
        fail_once(&f.pool, WRITE_BACK_QUEUED).await?;
        runtime.send(&completed(2, "run-1")?).await?;
        // The turn is being claimed: its link goes now, so the hand-over fails, and so does the write that puts it back.
        until_counted(&f.pool, "claims", 1).await?;
        drop(runtime);
        until_failed(&f.pool).await?;
        let mut runtime = f.runtime_for(&created.id).await?;
        let again = next_turn(&mut runtime, SENT_AGAIN_WITHIN).await?;
        assert_eq!(
            again.as_deref(),
            Some("once the link is back"),
            "the message never went out; its record says {:?} and the person's list {:?}",
            state_of(f, "held").await?,
            listed(f, &cookie, &id).await?
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_turn_left_being_sent_by_a_restart_is_listed_as_sent_and_frees_its_sandbox(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, LIFETIME_CONFIG, async |f| {
        f.clock.freeze();
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        let id = created.id.to_string();
        runtime.send(&started(1, "run-1")?).await?;
        f.until_sequence(&created.id, 1).await?;
        send(f, &cookie, &id, "held", "and the release notes").await?;
        // Every write that records it fails until the restart: the outcome is lost with the gateway's memory.
        sqlx::raw_sql(
            "CREATE FUNCTION gw_i_550_never() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 RAISE EXCEPTION 'could not extend file gw-i-550-made-up' USING ERRCODE = 'disk_full'; END $$;
             CREATE TRIGGER gw_i_550_never BEFORE UPDATE ON idempotency FOR EACH ROW
                 WHEN (OLD.execution_status = 'sending' AND NEW.execution_status IN ('delivered', 'queued'))
                 EXECUTE FUNCTION gw_i_550_never();",
        )
        .execute(&f.pool)
        .await?;
        runtime.send(&completed(2, "run-1")?).await?;
        assert_eq!(user_turn(&mut runtime).await?, "and the release notes");
        runtime.send(&started(3, "run-2")?).await?;
        runtime.send(&completed(4, "run-2")?).await?;
        f.until_sequence(&created.id, 4).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        sqlx::raw_sql("DROP TRIGGER gw_i_550_never ON idempotency")
            .execute(&f.pool)
            .await?;
        let _runtime = f.runtime_for(&created.id).await?;
        assert_eq!(state_of(f, "held").await?, "sending", "the outcome was lost");
        // What the person reads for it: sent (it was handed over, and its run ran).
        assert_eq!(
            listed(f, &cookie, &id).await?,
            vec![("and the release notes".to_owned(), "sent".to_owned())]
        );
        // Past the bound it no longer counts as in flight: the idle sandbox goes at its lifetime.
        tokio::time::sleep(Duration::from_secs(7)).await;
        let retired = tokio::time::timeout(support::liveness(), async {
            while f.backend.destroys.load(Ordering::SeqCst) == 0 {
                f.clock.advance(Duration::from_mins(1));
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            retired.is_ok(),
            "the idle sandbox stayed past its lifetime, kept for a turn left being sent"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_hand_over_longer_than_the_bound_stays_in_flight(pool: PgPool) -> TestResult {
    // A microVM workspace, whose snapshot asks its runtime first: one that never answers holds the hand-over for the
    // snapshot's walk (3/4 of 12 s), past the 3 s that being sent counts as in flight from its last write.
    let config = format!(
        "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n\
         [limits]\nio_timeout=1\n[files]\nsnapshot_seconds=12\n",
        "b".repeat(64)
    );
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        send(f, &cookie, created.id.as_str(), "slow", "after a long snapshot").await?;
        let (_, op) = link::request(&mut runtime).await?;
        assert!(matches!(op, WorkspaceOp::Manifest { .. }));
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(2500)).await;
            let fresh: bool = sqlx::query_scalar(
                "SELECT updated_at > CURRENT_TIMESTAMP - interval '3 seconds' FROM idempotency WHERE key = 'slow'",
            )
            .fetch_one(&f.pool)
            .await?;
            assert_eq!(state_of(f, "slow").await?, "sending");
            assert!(fresh, "a hand-over in progress stopped counting as in flight");
        }
        assert!(matches!(
            link::next_action(&mut runtime).await?,
            ClientFrame::UserMessage { .. }
        ));
        Ok(())
    })
    .await
}

/// The turns the runtime is handed within `within`, answered as it would: nothing yet (the caller answers).
async fn handed(runtime: &mut support::runtime::Runtime, within: Duration) -> Result<Vec<String>> {
    let mut turns = Vec::new();
    while let Some(text) = next_turn(runtime, within).await? {
        turns.push(text);
    }
    Ok(turns)
}

/// Collects turns until one holds every text of `wanted`, or `within` passes; returns them all.
async fn until_sent(
    runtime: &mut support::runtime::Runtime,
    wanted: &[&str],
    within: Duration,
) -> Result<Vec<String>> {
    let until = tokio::time::Instant::now() + within;
    let mut turns: Vec<String> = Vec::new();
    while !wanted
        .iter()
        .all(|text| turns.iter().any(|turn| turn.contains(text)))
    {
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        match next_turn(runtime, left).await? {
            Some(text) => turns.push(text),
            None => break,
        }
    }
    Ok(turns)
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_turn_sent_behind_another_unconfirmed_one_is_never_lost(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        let id = created.id.to_string();
        runtime.send(&started(1, "run-1")?).await?;
        runtime.send(&completed(2, "run-1")?).await?;
        f.until_sequence(&created.id, 2).await?;
        send(f, &cookie, &id, "a", "the tests").await?;
        assert_eq!(user_turn(&mut runtime).await?, "the tests");
        // Sent before the runtime answers the first: as in the real try, each may go out as a turn of its own.
        send(f, &cookie, &id, "b", "then the docs").await?;
        let mut early = handed(&mut runtime, Duration::from_millis(800)).await?;
        send(f, &cookie, &id, "c", "then the changelog").await?;
        early.extend(handed(&mut runtime, Duration::from_millis(800)).await?);
        // The runtime answers in order: the first starts its run, every later one is refused as busy.
        runtime.send(&started(3, "run-2")?).await?;
        for _ in &early {
            runtime.send(&busy()).await?;
        }
        runtime.send(&completed(4, "run-2")?).await?;
        f.until_sequence(&created.id, 4).await?;
        let list = listed(f, &cookie, &id).await?;
        assert!(
            !list.contains(&("then the docs".to_owned(), "sent".to_owned())),
            "listed as sent before it went: {list:?}"
        );
        let turns = until_sent(&mut runtime, &["then the docs", "then the changelog"], SENT_AGAIN_WITHIN).await?;
        assert!(
            turns.iter().any(|turn| turn.contains("then the docs"))
                && turns.iter().any(|turn| turn.contains("then the changelog")),
            "a message was lost: handed early {early:?}, then {turns:?}; b's record says {:?}, the list {:?}",
            state_of(f, "b").await?,
            listed(f, &cookie, &id).await?
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_turn_behind_a_started_run_waits_for_its_end(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        let id = created.id.to_string();
        runtime.send(&started(1, "run-1")?).await?;
        runtime.send(&completed(2, "run-1")?).await?;
        f.until_sequence(&created.id, 2).await?;
        send(f, &cookie, &id, "a", "the tests").await?;
        assert_eq!(user_turn(&mut runtime).await?, "the tests");
        runtime.send(&started(3, "run-2")?).await?;
        f.until_sequence(&created.id, 3).await?;
        send(f, &cookie, &id, "b", "then the docs").await?;
        assert_eq!(
            next_turn(&mut runtime, Duration::from_secs(2)).await?,
            None,
            "handed over while the run went on"
        );
        runtime.send(&completed(4, "run-2")?).await?;
        assert_eq!(
            next_turn(&mut runtime, SENT_AGAIN_WITHIN).await?.as_deref(),
            Some("then the docs")
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_turn_never_answered_holds_the_next_for_its_bound_and_is_sent_again(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        let id = created.id.to_string();
        runtime.send(&started(1, "run-1")?).await?;
        runtime.send(&completed(2, "run-1")?).await?;
        f.until_sequence(&created.id, 2).await?;
        send(f, &cookie, &id, "a", "the tests").await?;
        assert_eq!(user_turn(&mut runtime).await?, "the tests");
        let sent = tokio::time::Instant::now();
        send(f, &cookie, &id, "b", "then the docs").await?;
        // No answer: the next turn waits for the first's bound (3 x io_timeout, 6 s), not one more turn at once.
        assert_eq!(
            next_turn(&mut runtime, Duration::from_secs(4)).await?,
            None,
            "handed over behind a turn nobody answered"
        );
        let turns = until_sent(
            &mut runtime,
            &["then the docs", "the tests"],
            Duration::from_secs(30),
        )
        .await?;
        assert!(sent.elapsed() >= Duration::from_secs(5), "{turns:?}");
        assert!(
            turns.iter().any(|turn| turn.contains("then the docs")),
            "the second never went: {turns:?}"
        );
        // The first, never answered, is reclaim's: sent again, not lost.
        assert!(
            turns.iter().any(|turn| turn.contains("the tests")),
            "the unanswered first was lost: {turns:?}; its record says {:?}",
            state_of(f, "a").await?
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-550
/// The claim of a turn runs out of time while its link goes: nothing was handed over, so nothing has to be put back. The
/// message waits as before, and goes out once the runtime is linked again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_turn_whose_claim_runs_out_of_time_as_its_link_goes_waits_for_the_next(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        let id = created.id.to_string();
        runtime.send(&started(1, "run-1")?).await?;
        f.until_sequence(&created.id, 1).await?;
        send(f, &cookie, &id, "held", "once the link is back").await?;
        sqlx::raw_sql(LATE_CLAIM).execute(&f.pool).await?;
        runtime.send(&completed(2, "run-1")?).await?;
        until_counted(&f.pool, "claims", 1).await?;
        drop(runtime);
        // Longer than the claim may take: without a link it stays waiting, on every look.
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(
                state_of(f, "held").await?,
                "queued",
                "no link, no hand-over"
            );
        }
        let mut runtime = f.runtime_for(&created.id).await?;
        let again = next_turn(&mut runtime, SENT_AGAIN_WITHIN).await?;
        assert_eq!(again.as_deref(), Some("once the link is back"));
        Ok(())
    })
    .await
}

/// A message its sandbox was handed and never journaled; then the sandbox is gone from the engine, and the write that
/// gives its message to the next one fails once.
async fn lost_with_its_message(
    f: &Fixture,
    cookie: &str,
    owner: uuid::Uuid,
) -> Result<tqa_types::ConversationId> {
    let created = f.conversation(owner).await?;
    let mut runtime = f.runtime(&created).await?;
    runtime.send(&started(1, "run-1")?).await?;
    runtime.send(&completed(2, "run-1")?).await?;
    f.until_sequence(&created.id, 2).await?;
    send(
        f,
        cookie,
        created.id.as_str(),
        "handed",
        "and then the tests",
    )
    .await?;
    assert_eq!(user_turn(&mut runtime).await?, "and then the tests");
    tokio::time::timeout(support::liveness(), async {
        while state_of(f, "handed").await? != "sending"
            && state_of(f, "handed").await? != "delivered"
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await??;
    fail_once(&f.pool, PUT_BACK).await?;
    let lost = f.backend.list().await?.pop().ok_or("no sandbox")?;
    f.backend.lose(&lost).await?;
    Ok(created.id)
}

/// The next sandbox is given the message its lost one was handed.
async fn next_sandbox_gets_it(
    f: &Fixture,
    cookie: &str,
    id: &tqa_types::ConversationId,
) -> TestResult {
    let given = tokio::time::timeout(support::liveness(), async {
        loop {
            if f.backend.list_conversations().await?.contains(id) {
                let mut runtime = f.runtime_of_sandbox(id).await?;
                return next_turn(&mut runtime, SENT_AGAIN_WITHIN).await;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        matches!(&given, Ok(Ok(Some(text))) if text == "and then the tests"),
        "{given:?}; its record says {:?} and the person's list {:?}",
        state_of(f, "handed").await?,
        listed(f, cookie, id.as_str()).await?
    );
    Ok(())
}

// TEST: GW-I-550
/// A lost sandbox is replaced on its own record, and the write that gives the replacement its message fails once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_550_a_lost_sandboxs_message_whose_put_back_fails_goes_to_the_next(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = lost_with_its_message(f, &cookie, owner.id).await?;
        until_failed(&f.pool).await?;
        assert_eq!(
            f.backend.creates.load(Ordering::SeqCst),
            1,
            "the write before the replacement is made is the one that failed"
        );
        next_sandbox_gets_it(f, &cookie, &id).await
    })
    .await
}
