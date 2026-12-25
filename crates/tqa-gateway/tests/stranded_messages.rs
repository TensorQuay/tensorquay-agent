//! GW-I-558, GW-I-559 (found in review on 21 Dec 2026): a message the gateway had begun to hand to a sandbox is settled
//! when that sandbox ends. It goes out again when the sandbox never took it, and never twice when it did: a taken message
//! is in the task's journal, and the next runtime starts its run from there. A sandbox that ended without a replacement
//! (lost too often, refused) takes the message with it, and its person is told: it would only end the next one too.
//! GW-I-633 (25 Dec 2026): so for a message of any size.
#[path = "support/fixture.rs"]
mod support;

use std::{sync::atomic::Ordering, time::Duration};

use sqlx::PgPool;
use support::{Fixture, TestResult, liveness, runtime::Runtime};
use tqa_sandbox::SandboxBackend;
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

/// `[limits] io_timeout`, short: a link down for three of them counts as gone.
const SHORT_IO: Duration = Duration::from_secs(2);
const LIFETIME: Duration = Duration::from_hours(8);
const IDLE: Duration = Duration::from_mins(10);
const TEXT: &str = "Are you there?";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn config(ready_seconds: u8) -> String {
    format!(
        "[sandbox]\nready_seconds={ready_seconds}\n[limits]\nio_timeout={}",
        SHORT_IO.as_secs()
    )
}

async fn posted(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    says(f, cookie, id, TEXT).await
}

async fn says(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &serde_json::json!({"text": text, "attachments": []}),
        )
        .await?;
    assert_eq!(sent.status(), 202);
    Ok(())
}

/// The message's record as a gateway leaves it that ended, or lost the link, while it handed the message over.
async fn being_sent(f: &Fixture, id: &ConversationId) -> TestResult {
    let sending = sqlx::query(
        "UPDATE idempotency SET execution_status = 'sending', updated_at = CURRENT_TIMESTAMP \
         WHERE conversation_id = $1 AND route LIKE '%/messages' AND execution_status = 'queued'",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .execute(&f.pool)
    .await?
    .rows_affected();
    assert_eq!(sending, 1, "the message's record");
    Ok(())
}

/// The message's state and, when it failed, its cause.
async fn record(f: &Fixture, id: &ConversationId) -> Result<(String, Option<String>)> {
    Ok(sqlx::query_as(
        "SELECT execution_status, execution_error FROM idempotency \
         WHERE conversation_id = $1 AND route LIKE '%/messages'",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

async fn until(step: &str, within: Duration, done: impl Fn() -> bool) -> TestResult {
    tokio::time::timeout(within, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| format!("never happened: {step}"))?;
    Ok(())
}

/// The page hears that `held` messages wait and `dropped` weren't sent.
async fn queue_told(
    stream: &mut support::stream::Stream,
    held: usize,
    dropped: usize,
) -> TestResult {
    tokio::time::timeout(SHORT_IO * 3 + liveness(), async {
        loop {
            if let ServerFrame::MessageQueue {
                held: waiting,
                dropped: unsent,
                ..
            } = stream.next().await?.1
                && (waiting.len(), unsent.len()) == (held, dropped)
            {
                return Ok(());
            }
        }
    })
    .await
    .map_err(|_| format!("the page never heard: {held} waiting, {dropped} not sent"))?
}

/// The message failed: its cause.
async fn failed(f: &Fixture, id: &ConversationId) -> Result<Option<String>> {
    tokio::time::timeout(SHORT_IO * 3 + liveness(), async {
        loop {
            let (state, cause) = record(f, id).await?;
            if state == "failed" {
                return Ok(cause);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "the message neither went out nor failed")?
}

/// No sandbox is made for the task from here on.
async fn none_made(f: &Fixture, sandboxes: usize, why: &str) -> TestResult {
    for _ in 0..3 {
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(f.backend.creates.load(Ordering::SeqCst), sandboxes, "{why}");
    Ok(())
}

/// The next sandbox's runtime, once the task has one.
async fn replacement(f: &Fixture, id: &ConversationId, sandboxes: usize) -> Result<Runtime> {
    let made = || f.backend.creates.load(Ordering::SeqCst) >= sandboxes;
    until(
        "the task got its next sandbox",
        SHORT_IO * 3 + liveness(),
        made,
    )
    .await?;
    f.forget_runtime(id)?;
    Box::pin(f.runtime_of_sandbox(id)).await
}

/// The message in the task's journal, as its runtime writes it when it takes it, before the run starts.
async fn journaled(f: &Fixture, runtime: &mut Runtime, id: &ConversationId) -> TestResult {
    journaled_as(f, runtime, id, TEXT).await
}

async fn journaled_as(
    f: &Fixture,
    runtime: &mut Runtime,
    id: &ConversationId,
    text: &str,
) -> TestResult {
    runtime
        .send(&ServerFrame::Event {
            seq: 1.into(),
            run_id: None,
            step: None,
            ts: "2026-12-22T12:00:00Z".into(),
            event: Event::MessageUser {
                text: text.into(),
                attachments: Vec::new(),
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: None,
            },
        })
        .await?;
    f.until_sequence(id, 1).await
}

// TEST: GW-I-558
/// Case A: the gateway restarts while it hands a message over, and the old sandbox never registers again. Its start
/// fails and it is removed; the message must not stay "being sent" with nobody to send it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_message_being_sent_to_a_sandbox_that_never_comes_back_goes_to_the_next(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, &config(1), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        drop(f.runtime(&task).await?);
        f.until_unlinked(&task.id).await?;
        posted(f, &cookie, &task.id).await?;
        being_sent(f, &task.id).await?;
        f.restart_keeping_clock().await?;
        let mut next = replacement(f, &task.id, 2).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut next).await.as_deref(),
            Some(TEXT)
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-558
/// Its next sandbox doesn't start either: the message fails and says so, and no third is made for it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_message_whose_next_sandbox_fails_too_is_told_to_its_person(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, &config(1), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        drop(f.runtime(&task).await?);
        f.until_unlinked(&task.id).await?;
        posted(f, &cookie, &task.id).await?;
        being_sent(f, &task.id).await?;
        f.restart_keeping_clock().await?;
        assert_eq!(
            failed(f, &task.id).await?.as_deref(),
            Some("sandbox_failed")
        );
        none_made(f, 2, "one more, once").await?;
        Ok(())
    })
    .await
}

/// Case B: the runtime registered, then its link went for good with the message half handed over; its container still
/// runs. `past` moves the clock over the limit that ends the sandbox.
async fn link_gone(f: &Fixture, past: Duration) -> TestResult {
    let (user, cookie) = f.admin().await?;
    let task = f.conversation(user.id).await?;
    f.clock.freeze();
    let runtime = f.runtime(&task).await?;
    f.clock.observed().await?;
    drop(runtime);
    f.until_unlinked(&task.id).await?;
    posted(f, &cookie, &task.id).await?;
    being_sent(f, &task.id).await?;
    // The worker has seen the message: its idle time counts from there.
    f.clock.observed().await?;
    f.clock.observed().await?;
    let mut stream = f.stream(&task.id, &cookie, 0).await?;
    f.clock.advance(past);
    let gone = || f.backend.destroys.load(Ordering::SeqCst) == 1;
    until("the sandbox was retired", SHORT_IO * 3 + liveness(), gone).await?;
    // It waits again, maybe for long: the page shows it so, not as on its way.
    queue_told(&mut stream, 1, 0).await?;
    let mut next = replacement(f, &task.id, 2).await?;
    assert_eq!(
        support::runtime::expected_turn(&mut next).await.as_deref(),
        Some(TEXT)
    );
    Ok(())
}

// TEST: GW-I-559
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_559_a_message_half_handed_over_keeps_no_idle_sandbox_whose_link_is_gone(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| link_gone(f, IDLE).await).await
}

// TEST: GW-I-559
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_559_nor_one_past_its_lifetime(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        link_gone(f, LIFETIME).await
    })
    .await
}

// TEST: GW-I-559
/// The duplicate: the runtime had taken the message, so it is in the journal, and its link went before the run started
/// and before the gateway knew. The next runtime starts that run from the journal: it must exist, and must not be sent
/// the message a second time.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_559_a_message_its_runtime_had_taken_is_not_sent_twice(pool: PgPool) -> TestResult {
    taken_once(pool, TEXT).await
}

async fn taken_once(pool: PgPool, text: &str) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        says(f, &cookie, &task.id, text).await?;
        assert!(matches!(
            runtime.action().await?,
            ClientFrame::UserMessage { .. }
        ));
        journaled_as(f, &mut runtime, &task.id, text).await?;
        sqlx::query(
            "UPDATE idempotency SET execution_status = 'sending' WHERE conversation_id = $1",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?;
        drop(runtime);
        f.clock.observed().await?;
        f.clock.observed().await?;
        f.clock.advance(IDLE);
        let mut next = replacement(f, &task.id, 2).await?;
        // Its runtime starts the run from the journal, as the real one does, and ends it: while a run goes, a message sent
        // again would only wait behind it.
        let run: tqa_types::RunId = "r-1".parse()?;
        for (seq, event) in [
            (
                2_u64,
                Event::RunStarted {
                    run_id: run.clone(),
                },
            ),
            (
                3,
                Event::RunCompleted {
                    run_id: run.clone(),
                },
            ),
        ] {
            next.send(&ServerFrame::Event {
                seq: seq.into(),
                run_id: Some(run.clone()),
                step: None,
                ts: "2026-12-22T12:00:01Z".into(),
                event,
            })
            .await?;
        }
        f.until_sequence(&task.id, 3).await?;
        let again = next.try_action(SHORT_IO * 4).await?;
        assert!(again.is_none(), "sent twice: {again:?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-633
/// The same with a long paste. Its event is over the size kept in the events' table, which then holds only where it lies:
/// it is no less a message, and sent twice it would be done twice.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_633_a_long_message_its_runtime_had_taken_is_not_sent_twice(
    pool: PgPool,
) -> TestResult {
    let line = "Move this one too.\n";
    let text = line.repeat(tqa_types::MAX_USER_MESSAGE_BYTES / line.len());
    taken_once(pool, &text).await
}

// TEST: GW-I-633
/// Another event that the table holds only the place of, outside any run as a message is, says nothing of the message: that
/// one was never taken, so it goes to the next sandbox.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_633_another_event_kept_outside_the_table_is_no_message(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        posted(f, &cookie, &task.id).await?;
        assert!(matches!(
            runtime.action().await?,
            ClientFrame::UserMessage { .. }
        ));
        // A zero byte can't be kept in the table, whatever the event's size.
        runtime
            .send(&ServerFrame::Event {
                seq: 1.into(),
                run_id: None,
                step: None,
                ts: "2026-12-22T12:00:00Z".into(),
                event: Event::WatcherEnded {
                    watcher: "w1".into(),
                    reason: tqa_types::WatcherEndReason::Exited,
                    status: Some("exit status: 1\0".into()),
                },
            })
            .await?;
        f.until_sequence(&task.id, 1).await?;
        let kept_outside: bool =
            sqlx::query_scalar("SELECT frame IS NULL FROM events WHERE conversation_id = $1")
                .bind(Uuid::parse_str(task.id.as_str())?)
                .fetch_one(&f.pool)
                .await?;
        assert!(kept_outside, "the case needs an event kept as a file");
        drop(runtime);
        f.clock.observed().await?;
        f.clock.observed().await?;
        f.clock.advance(IDLE);
        let mut next = replacement(f, &task.id, 2).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut next).await.as_deref(),
            Some(TEXT)
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-559
/// What an upgrade finds: a task from long ago whose last message was journaled and never answered. Nothing starts a
/// sandbox for it, neither an admission pass nor a start of the gateway; only a task whose sandbox has just ended does.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_559_an_old_task_never_answered_starts_nothing(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, &config(30), async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let frame = serde_json::to_value(ServerFrame::Event {
            seq: 1.into(),
            run_id: None,
            step: None,
            ts: "2026-06-01T12:00:00Z".into(),
            event: Event::MessageUser {
                text: TEXT.into(),
                attachments: Vec::new(),
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: None,
            },
        })?;
        sqlx::query(
            "INSERT INTO events (conversation_id, seq, ts, frame, created_at) \
             VALUES ($1, 1, '2026-06-01T12:00:00Z', $2, '2026-06-01T12:00:00Z')",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .bind(sqlx::types::Json(frame))
        .execute(&f.pool)
        .await?;
        none_made(f, 0, "an admission pass").await?;
        f.restart_keeping_clock().await?;
        none_made(f, 0, "a start of the gateway").await
    })
    .await
}

/// The task's sandbox lost and replaced four times: the runtime of the fifth, whose loss is the last (GW-I-114).
async fn lost_four_times(f: &Fixture, task: &tqa_gateway::Conversation) -> Result<Runtime> {
    let mut runtime = f.runtime(task).await?;
    f.clock.freeze();
    f.clock.observed().await?;
    // Replaced after 0, 5, 15 and 45 s: small steps, as ten minutes would forget the losses.
    for made in 2..=5 {
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        by_seconds(f, "a lost sandbox was replaced", || {
            f.backend.creates.load(Ordering::SeqCst) >= made
        })
        .await?;
        runtime = replacement(f, &task.id, made).await?;
        // The start is over once the worker reads the clock again: lost before that, the start itself would fail.
        f.clock.observed().await?;
    }
    Ok(runtime)
}

// TEST: GW-I-558
/// Five losses in ten minutes end the task's sandboxes until its person writes again (GW-I-114). A message being sent to
/// the fifth isn't put back: it may be what ends them.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_message_being_sent_to_a_sandbox_lost_too_often_fails_and_is_told(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let runtime = lost_four_times(f, &task).await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        posted(f, &cookie, &task.id).await?;
        being_sent(f, &task.id).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        // Nothing is waited for after the fifth: only the worker's next look.
        f.clock.advance(Duration::from_secs(1));
        assert_eq!(
            failed(f, &task.id).await?.as_deref(),
            Some("sandbox_failed")
        );
        told(&mut stream).await?;
        none_made(f, 5, "past the loss limit").await
    })
    .await
}

/// Waits for `step` while a frozen clock moves on, two seconds at a time.
async fn by_seconds(f: &Fixture, step: &str, done: impl Fn() -> bool) -> TestResult {
    tokio::time::timeout(liveness(), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(50)).await;
            f.clock.advance(Duration::from_secs(2));
        }
    })
    .await
    .map_err(|_| format!("never happened: {step}"))?;
    Ok(())
}

/// The person is told that the sandbox failed.
async fn told(stream: &mut support::stream::Stream) -> TestResult {
    for _ in 0..64 {
        if let ServerFrame::Error { code, .. } = stream.next().await?.1 {
            assert_eq!(code, tqa_types::ErrorCode::SandboxFailed);
            return Ok(());
        }
    }
    Err("the person was never told".into())
}

// TEST: GW-I-558
/// A refused runtime ends its sandbox without a replacement. Its removal fails twice and succeeds in the background,
/// which must still know why the sandbox ended: the message fails, and isn't put back for a sandbox refused as well.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_removal_retried_later_still_knows_why_its_sandbox_ended(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        posted(f, &cookie, &task.id).await?;
        let made = || f.backend.creates.load(Ordering::SeqCst) == 1;
        until("the task got its sandbox", liveness(), made).await?;
        being_sent(f, &task.id).await?;
        f.backend.fail_destroys.store(2, Ordering::SeqCst);
        // Below the oldest revision the link accepts.
        assert!(f.runtime_at(&task.id, 1).await.is_err(), "accepted");
        let tried = || f.backend.destroys.load(Ordering::SeqCst) >= 2;
        until("its removal failed twice", liveness(), tried).await?;
        assert_eq!(
            record(f, &task.id).await?.0,
            "sending",
            "not while it may still run"
        );
        f.clock.advance(Duration::from_secs(5));
        assert_eq!(
            failed(f, &task.id).await?.as_deref(),
            Some("sandbox_failed")
        );
        none_made(f, 1, "refused without a replacement").await
    })
    .await
}

/// The person's Stop of run `r-1`, its record left as being sent.
async fn stop_being_sent(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/runs/r-1/cancel"),
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &serde_json::json!({}),
        )
        .await?;
    assert_eq!(sent.status(), 202);
    let sending = sqlx::query(
        "UPDATE idempotency SET execution_status = 'sending', updated_at = CURRENT_TIMESTAMP \
         WHERE conversation_id = $1 AND route LIKE '%/cancel' AND execution_status = 'queued'",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .execute(&f.pool)
    .await?
    .rows_affected();
    assert_eq!(sending, 1, "the Stop's record");
    Ok(())
}

/// Run `r-1` at `seq`, as `runtime` reports it.
async fn run(
    f: &Fixture,
    runtime: &mut Runtime,
    id: &ConversationId,
    seq: u64,
    event: Event,
) -> TestResult {
    runtime
        .send(&ServerFrame::Event {
            seq: seq.into(),
            run_id: Some("r-1".parse()?),
            step: None,
            ts: "2026-12-22T12:00:00Z".into(),
            event,
        })
        .await?;
    f.until_sequence(id, seq).await
}

// TEST: GW-I-558
/// A Stop half handed over when its sandbox ends reaches the next one, which would otherwise go on with the run its
/// person stopped.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_stop_being_sent_reaches_the_sandbox_that_resumes_its_run(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        let run_id: tqa_types::RunId = "r-1".parse()?;
        let started = Event::RunStarted {
            run_id: run_id.clone(),
        };
        run(f, &mut runtime, &task.id, 1, started).await?;
        f.clock.observed().await?;
        f.clock.observed().await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        stop_being_sent(f, &cookie, &task.id).await?;
        // Its lifetime and the grace for a run that goes.
        f.clock.advance(LIFETIME * 2);
        let mut next = replacement(f, &task.id, 2).await?;
        let stop = next.try_action(liveness()).await?;
        assert!(
            matches!(stop, Some(ClientFrame::RunCancel { .. })),
            "the run its person stopped goes on: {stop:?}"
        );
        run(f, &mut next, &task.id, 2, Event::RunCancelled { run_id }).await
    })
    .await
}

// TEST: GW-I-558
/// A message and the Stop after it, both being sent, and the runtime took neither: the message ends as stopped. Put
/// back, it would be answered after its person stopped it; and no sandbox is made only to be told to stop.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_message_stopped_before_it_was_taken_is_never_answered(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        f.clock.observed().await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        posted(f, &cookie, &task.id).await?;
        being_sent(f, &task.id).await?;
        stop_being_sent(f, &cookie, &task.id).await?;
        f.clock.observed().await?;
        f.clock.observed().await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        f.clock.advance(IDLE);
        let gone = || f.backend.destroys.load(Ordering::SeqCst) == 1;
        until("the sandbox was retired", SHORT_IO * 3 + liveness(), gone).await?;
        tokio::time::timeout(liveness(), async {
            while record(f, &task.id).await?.0 == "sending" {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await
        .map_err(|_| "the message was never settled")??;
        assert_eq!(record(f, &task.id).await?.0, "cancelled");
        // Neither waiting nor not sent: the page lets it go.
        queue_told(&mut stream, 0, 0).await?;
        none_made(f, 1, "nothing is left to stop").await
    })
    .await
}

// TEST: GW-I-559
/// An older message is in the journal, never answered; a newer one was being sent and never taken. The older one's place
/// in the journal says nothing about the newer, which goes out.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_559_an_older_unanswered_message_hides_no_newer_one(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        f.clock.observed().await?;
        journaled(f, &mut runtime, &task.id).await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        posted(f, &cookie, &task.id).await?;
        being_sent(f, &task.id).await?;
        f.clock.observed().await?;
        f.clock.observed().await?;
        f.clock.advance(IDLE);
        let mut next = replacement(f, &task.id, 2).await?;
        // As a real runtime does, it answers the older one from the journal first. After that run nothing would send a
        // newer one that counts as taken.
        let run_id: tqa_types::RunId = "r-1".parse()?;
        let started = Event::RunStarted {
            run_id: run_id.clone(),
        };
        run(f, &mut next, &task.id, 2, started).await?;
        run(f, &mut next, &task.id, 3, Event::RunCompleted { run_id }).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut next).await.as_deref(),
            Some(TEXT)
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-559
/// A runtime that takes messages and journals nothing, twice over: the message is put back once. When its next sandbox
/// goes the same way it fails and its person is told, and no third is made for it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_559_a_message_nobody_journals_is_put_back_once(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        posted(f, &cookie, &task.id).await?;
        f.clock.freeze();
        for made in 1..=2 {
            assert_eq!(
                support::runtime::expected_turn(&mut runtime)
                    .await
                    .as_deref(),
                Some(TEXT)
            );
            assert_eq!(f.backend.creates.load(Ordering::SeqCst), made);
            let gone = || f.backend.destroys.load(Ordering::SeqCst) >= made;
            tokio::time::timeout(liveness(), async {
                while !gone() {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    f.clock.moves_on();
                }
            })
            .await
            .map_err(|_| "its sandbox never went")?;
            if made == 1 {
                runtime = replacement(f, &task.id, 2).await?;
            }
        }
        assert_eq!(
            failed(f, &task.id).await?.as_deref(),
            Some("sandbox_failed")
        );
        told(&mut stream).await?;
        none_made(f, 2, "put back once").await
    })
    .await
}

// TEST: GW-I-558
/// The same end, but the runtime had taken the message: it stands in the transcript and the next runtime answers it.
/// Told as not sent, with Send again beside it, it would be answered twice.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_journaled_message_is_never_told_as_not_sent(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = lost_four_times(f, &task).await?;
        posted(f, &cookie, &task.id).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut runtime)
                .await
                .as_deref(),
            Some(TEXT)
        );
        journaled(f, &mut runtime, &task.id).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.clock.advance(Duration::from_secs(1));
        told(&mut stream).await?;
        none_made(f, 5, "past the loss limit").await?;
        assert_eq!(record(f, &task.id).await?, ("delivered".into(), None));
        // The person writes again: the next runtime gets that message, and has the older one from the journal.
        says(f, &cookie, &task.id, "And now?").await?;
        let mut next = replacement(f, &task.id, 6).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut next).await.as_deref(),
            Some("And now?")
        );
        let again = next.try_action(SHORT_IO).await?;
        assert!(again.is_none(), "sent twice: {again:?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-558
/// The sandbox's removal fails twice and is retried in the background, and there the store fails as its record goes. The
/// next try settles by why the sandbox ended, its idle time, not by being a retry: the message goes to the next one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_558_a_store_failure_as_the_record_goes_forgets_no_reason(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        f.clock.observed().await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        posted(f, &cookie, &task.id).await?;
        being_sent(f, &task.id).await?;
        f.backend.fail_destroys.store(2, Ordering::SeqCst);
        // A sequence counts the tries, as it isn't rolled back with them.
        sqlx::raw_sql(
            "CREATE SEQUENCE tries; \
             CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN PERFORM nextval('tries'); RAISE EXCEPTION 'synthetic'; END $$; \
             CREATE TRIGGER refuse BEFORE DELETE ON sandbox_instances FOR EACH ROW EXECUTE FUNCTION refuse();",
        )
        .execute(&f.pool)
        .await?;
        for _ in 0..12 {
            f.clock.observed().await?;
        }
        f.clock.advance(IDLE);
        by_seconds(f, "its removal failed twice", || {
            f.backend.destroys.load(Ordering::SeqCst) >= 2
        })
        .await?;
        // Small steps: the retries in the background have ten minutes in all.
        tokio::time::timeout(liveness(), async {
            while !sqlx::query_scalar::<_, bool>("SELECT is_called FROM tries")
                .fetch_one(&f.pool)
                .await?
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
                f.clock.advance(Duration::from_secs(2));
            }
            Ok::<_, sqlx::Error>(())
        })
        .await
        .map_err(|_| "its record's removal was never tried")??;
        assert_eq!(f.backend.creates.load(Ordering::SeqCst), 1, "in the background, nothing starts beside it");
        sqlx::raw_sql("DROP TRIGGER refuse ON sandbox_instances")
            .execute(&f.pool)
            .await?;
        by_seconds(f, "the task got its next sandbox", || {
            f.backend.creates.load(Ordering::SeqCst) >= 2
        })
        .await?;
        let mut next = replacement(f, &task.id, 2).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut next).await.as_deref(),
            Some(TEXT)
        );
        Ok(())
    })
    .await
}

/// The message is with the task's sandbox, which hasn't journaled it, and that sandbox is off its network.
async fn handed_to_one_cut_off(
    f: &Fixture,
    cookie: &str,
    task: &tqa_gateway::Conversation,
) -> TestResult {
    let mut runtime = f.runtime(task).await?;
    posted(f, cookie, &task.id).await?;
    assert_eq!(
        support::runtime::expected_turn(&mut runtime)
            .await
            .as_deref(),
        Some(TEXT)
    );
    until_delivered(f, &task.id).await?;
    let live = f.backend.list().await?;
    let cut = live
        .iter()
        .find(|s| s.conversation_id == task.id)
        .ok_or("no sandbox")?;
    f.backend
        .without_address
        .lock()
        .map_err(|_| "lock")?
        .insert(cut.id.clone());
    drop(runtime);
    Ok(())
}

// TEST: GW-I-574
/// Each sandbox takes the message and is lost before it journals it. As before 18.6.1 it is tried again, quietly, with each
/// replacement; only the loss that ends the replacing (the fifth in ten minutes, GW-I-114) tells its person, once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_574_a_message_is_tried_with_each_replacement_until_the_replacing_ends(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        posted(f, &cookie, &task.id).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        for sandbox in 1..=5 {
            let linked = tokio::time::Instant::now();
            assert_eq!(
                support::runtime::expected_turn(&mut runtime)
                    .await
                    .as_deref(),
                Some(TEXT),
                "sandbox {sandbox}"
            );
            let took = linked.elapsed();
            assert!(
                took < SHORT_IO * 3,
                "sandbox {sandbox}: only after {took:?}"
            );
            until_delivered(f, &task.id).await?;
            assert_eq!(record(f, &task.id).await?.1, None, "nothing is said of it");
            let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
            f.backend.lose(&lost).await?;
            drop(runtime);
            if sandbox == 5 {
                break;
            }
            by_seconds(f, "a lost sandbox was replaced", || {
                f.backend.creates.load(Ordering::SeqCst) > sandbox
            })
            .await?;
            runtime = replacement(f, &task.id, sandbox + 1).await?;
            f.clock.observed().await?;
        }
        f.clock.advance(Duration::from_secs(1));
        assert_eq!(
            failed(f, &task.id).await?.as_deref(),
            Some("sandbox_failed")
        );
        told(&mut stream).await?;
        none_made(f, 5, "past the loss limit").await
    })
    .await
}

async fn until_delivered(f: &Fixture, id: &ConversationId) -> TestResult {
    tokio::time::timeout(liveness(), async {
        while record(f, id).await?.0 != "delivered" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await?
}

/// The replacement's first turn is the message, before the gateway could have wondered whether anyone took it (`reclaim`
/// asks after three io timeouts).
async fn taken_at_once(f: &Fixture, id: &ConversationId) -> TestResult {
    let mut next = replacement(f, id, 2).await?;
    let linked = tokio::time::Instant::now();
    assert_eq!(
        support::runtime::expected_turn(&mut next).await.as_deref(),
        Some(TEXT)
    );
    let took = linked.elapsed();
    assert!(took < SHORT_IO * 3, "only after {took:?}");
    Ok(())
}

// TEST: GW-I-574
/// A lost sandbox that is replaced at once keeps its task's record, so nothing "ends": the message it was handed and
/// never journaled still goes to the replacement. Here the gateway restarts and finds the sandbox lost.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_574_a_message_handed_to_a_sandbox_lost_at_the_start_goes_to_its_replacement(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        handed_to_one_cut_off(f, &cookie, &task).await?;
        f.restart().await?;
        taken_at_once(f, &task.id).await
    })
    .await
}

// TEST: GW-I-574
/// The same on a running gateway, which replaces the sandbox once it counts as lost.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_574_a_message_handed_to_a_sandbox_lost_meanwhile_goes_to_its_replacement(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        handed_to_one_cut_off(f, &cookie, &task).await?;
        // It counts as lost after two minutes off its network.
        f.clock.freeze();
        by_seconds(f, "the sandbox off its network was replaced", || {
            f.backend.creates.load(Ordering::SeqCst) >= 2
        })
        .await?;
        taken_at_once(f, &task.id).await
    })
    .await
}
