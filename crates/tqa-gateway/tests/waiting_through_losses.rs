//! GW-I-652: a message no run has taken yet is in the task's list for as long as the gateway has it. GW-I-694: when it can
//! be taken back.
#[path = "support/fixture.rs"]
mod support;

use std::{sync::atomic::Ordering, time::Duration};

use sqlx::PgPool;
use support::{Fixture, TestResult, liveness, runtime::Runtime};
use tqa_sandbox::SandboxBackend;
use tqa_types::{ConversationId, Event, ServerFrame};
use uuid::Uuid;

const SHORT_IO: Duration = Duration::from_secs(2);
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

async fn until_delivered(f: &Fixture, id: &ConversationId) -> TestResult {
    tokio::time::timeout(liveness(), async {
        while record(f, id).await?.0 != "delivered" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await?
}

/// What the task's list says of the message: its state and, of one that went out, whether a run took it.
async fn listed(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<(String, bool)>> {
    let path = format!("/api/v1/conversations/{id}/messages/queued");
    let body: serde_json::Value = f.get(&path, cookie).await?.json().await?;
    let items = body["items"].as_array().ok_or("items")?;
    // Up to where the journal had been read: with it a page knows whether its own transcript is older or newer.
    let stored: Option<i64> =
        sqlx::query_scalar("SELECT MAX(seq) FROM events WHERE conversation_id::text = $1")
            .bind(id.as_str())
            .fetch_one(&f.pool)
            .await?;
    assert_eq!(body["seq"], stored.unwrap_or(0), "{body}");
    let said = items.iter().map(|item| {
        assert_eq!(item["text"], TEXT);
        let state = item["state"].as_str().unwrap_or_default().to_owned();
        (state, item["taken"] != false)
    });
    Ok(said.collect())
}

fn one(state: &str, taken: bool) -> Vec<(String, bool)> {
    vec![(state.to_owned(), taken)]
}

async fn status(f: &Fixture, id: &ConversationId, status: &str) -> TestResult {
    sqlx::query("UPDATE idempotency SET execution_status = $2 WHERE conversation_id = $1")
        .bind(Uuid::parse_str(id.as_str())?)
        .bind(status)
        .execute(&f.pool)
        .await?;
    Ok(())
}

/// A run taking the message: it stands in the journal, then its run starts.
fn taken() -> Result<[(u64, Event); 2]> {
    let message = Event::MessageUser {
        text: TEXT.into(),
        attachments: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
    };
    let started = Event::RunStarted {
        run_id: "r-1".parse()?,
    };
    Ok([(1, message), (2, started)])
}

fn journaled(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

// TEST: GW-I-652
/// Its environment is lost three times, each time after it was handed the message and before it took it. The gateway puts
/// it back only as it makes the next one: until then it counts as handed over, through the whole countdown.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_652_a_message_no_run_has_taken_is_always_listed(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let id = &task.id;
        posted(f, &cookie, id).await?;
        assert_eq!(listed(f, &cookie, id).await?, one("waiting_for_slot", true));
        let mut runtime = replacement(f, id, 1).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        for sandbox in 1..=3 {
            assert_eq!(
                support::runtime::expected_turn(&mut runtime)
                    .await
                    .as_deref(),
                Some(TEXT)
            );
            until_delivered(f, id).await?;
            assert_eq!(
                listed(f, &cookie, id).await?,
                one("sent", false),
                "sandbox {sandbox}"
            );
            let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
            f.backend.lose(&lost).await?;
            drop(runtime);
            if sandbox > 1 {
                f.clock.observed().await?;
                f.clock.advance(Duration::from_secs(1));
                f.clock.observed().await?;
                assert_eq!(
                    f.backend.creates.load(Ordering::SeqCst),
                    sandbox,
                    "it counts down"
                );
                assert_eq!(
                    listed(f, &cookie, id).await?,
                    one("sent", false),
                    "loss {sandbox}"
                );
            }
            by_seconds(f, "a lost sandbox was replaced", || {
                f.backend.creates.load(Ordering::SeqCst) > sandbox
            })
            .await?;
            assert_eq!(
                listed(f, &cookie, id).await?,
                one("held", true),
                "loss {sandbox}"
            );
            runtime = replacement(f, id, sandbox + 1).await?;
            f.clock.observed().await?;
        }
        // The fourth takes it: first the message stands in the journal, then its run starts.
        assert_eq!(
            support::runtime::expected_turn(&mut runtime)
                .await
                .as_deref(),
            Some(TEXT)
        );
        until_delivered(f, id).await?;
        for (seq, event) in taken()? {
            runtime.send(&journaled(seq, event)).await?;
            f.until_sequence(id, seq).await?;
            assert_eq!(
                listed(f, &cookie, id).await?,
                one("sent", true),
                "event {seq}"
            );
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-652
/// One that never waited behind a run is off the list once a run took it, as before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_652_one_taken_at_once_leaves_the_list(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        posted(f, &cookie, &task.id).await?;
        let turn = runtime.action().await?;
        until_delivered(f, &task.id).await?;
        assert_eq!(listed(f, &cookie, &task.id).await?, one("sent", false));
        // Just on its way, before the gateway knows that it got there.
        status(f, &task.id, "sending").await?;
        assert_eq!(listed(f, &cookie, &task.id).await?, one("sent", false));
        status(f, &task.id, "delivered").await?;
        // In the journal already, its run not started yet: the transcript has it, the list doesn't.
        assert!(matches!(turn, tqa_types::ClientFrame::UserMessage { .. }));
        for (seq, event) in taken()? {
            runtime.send(&journaled(seq, event)).await?;
            f.until_sequence(&task.id, seq).await?;
            assert_eq!(listed(f, &cookie, &task.id).await?, [], "event {seq}");
        }
        Ok(())
    })
    .await
}

/// The answer to Cancel on the task's one listed message.
async fn cancelled(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<reqwest::StatusCode> {
    let path = format!("/api/v1/conversations/{id}/messages/queued");
    let body: serde_json::Value = f.get(&path, cookie).await?.json().await?;
    let message = body["items"][0]["id"].as_str().ok_or("no message")?;
    Ok(f.client
        .delete(f.url(&format!("{path}/{message}")))
        .header("origin", f.origin())
        .header("cookie", cookie)
        .header("idempotency-key", Uuid::now_v7().to_string())
        .send()
        .await?
        .status())
}

// TEST: GW-I-694
/// While its first environment starts it can't be taken back. Put back after that one was lost, it can while the next
/// starts, as the page offers: that environment never hears of it, and takes what the person writes next.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_694_one_put_back_can_be_cancelled_while_the_next_environment_starts(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(30), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let id = &task.id;
        posted(f, &cookie, id).await?;
        until("its environment was made", liveness(), || {
            f.backend.creates.load(Ordering::SeqCst) == 1
        })
        .await?;
        assert_eq!(cancelled(f, &cookie, id).await?, 409, "its first start");
        let mut runtime = replacement(f, id, 1).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        let turn = support::runtime::expected_turn(&mut runtime).await;
        assert_eq!(turn.as_deref(), Some(TEXT));
        until_delivered(f, id).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        by_seconds(f, "the lost sandbox was replaced", || {
            f.backend.creates.load(Ordering::SeqCst) == 2
        })
        .await?;
        assert_eq!(listed(f, &cookie, id).await?, one("held", true));
        assert_eq!(cancelled(f, &cookie, id).await?, 204, "put back");
        assert_eq!(listed(f, &cookie, id).await?, []);
        assert_eq!(record(f, id).await?.0, "cancelled");
        let mut runtime = replacement(f, id, 2).await?;
        says(f, &cookie, id, "Then this instead.").await?;
        let turn = support::runtime::expected_turn(&mut runtime).await;
        assert_eq!(turn.as_deref(), Some("Then this instead."));
        Ok(())
    })
    .await
}
