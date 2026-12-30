//! GW-I-322: a message whose environment could not start is kept, never lost. The queued list shows it dropped with
//! the start's reason, open streams hear `message.queue` with it, so a page that reloads finds "Not sent, because the
//! environment couldn't start"; Send again starts the work once the environment can; Dismiss removes it (14 Nov 2026:
//! the 24 h run's lane and a person alike saw nothing after a first start that failed under an engine stall).
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::atomic::Ordering;
use support::{Fixture, TestResult};
use tqa_types::{ConversationId, ErrorCode, SandboxState, ServerFrame};

async fn listed(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let response = f
        .get(
            &format!("/api/v1/conversations/{id}/messages/queued"),
            cookie,
        )
        .await?;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await?;
    Ok(body["items"].as_array().cloned().unwrap_or_default())
}

// TEST: GW-I-322
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_322_a_message_whose_environment_could_not_start_is_listed_as_dropped_with_its_reason(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = &conversation.id;
        let path = format!("/api/v1/conversations/{id}/messages");
        f.backend.fail_create.store(true, Ordering::SeqCst);
        let mut stream = f.stream(id, &cookie, 0).await?;
        let accepted = f
            .action(&path, &cookie, Some("first"), &json!({"text": "Start the work."}))
            .await?;
        assert_eq!(accepted.status(), 202);
        let message = accepted.json::<Value>().await?["message_id"]
            .as_str()
            .ok_or("message_id")?
            .to_owned();
        // The open stream hears the retryable failure, then the queue with the message under dropped.
        let mut heard = Vec::new();
        while heard.len() < 4 {
            let (sequence, frame) = match stream.next().await {
                Ok(next) => next,
                Err(error) => return Err(format!("no queue frame after {heard:?}: {error}").into()),
            };
            assert_eq!(sequence, None, "{frame:?}");
            let queue = matches!(frame, ServerFrame::MessageQueue { .. });
            heard.push(frame);
            if queue {
                break;
            }
        }
        assert!(
            heard.iter().any(|frame| matches!(frame, ServerFrame::Error { code, retryable: true, .. } if *code == ErrorCode::SandboxFailed)),
            "{heard:?}"
        );
        assert!(
            heard.iter().any(|frame| matches!(frame, ServerFrame::MessageQueue { held, dropped, sent: None } if held.is_empty() && *dropped == [message.clone()])),
            "{heard:?}"
        );
        // The state notice came among them: the sandbox reads failed.
        assert!(
            heard.iter().any(|frame| matches!(frame, ServerFrame::SessionReady { sandbox, .. } if sandbox.state == SandboxState::Failed)),
            "{heard:?}"
        );
        // What a reload reads: the message, dropped, with the start's reason; nothing else of it is stored.
        let items = listed(f, &cookie, id).await?;
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0]["id"], message);
        assert_eq!(items[0]["state"], "dropped");
        assert_eq!(items[0]["reason"], "sandbox_failed");
        assert_eq!(items[0]["text"], "Start the work.");
        assert_eq!(f.stream(id, &cookie, 0).await.map_err(|e| format!("later stream: {e}"))?.initial, SandboxState::Failed);
        // Dismissed by its author: gone from the list.
        let dismissed = f
            .client
            .delete(f.url(&format!("{path}/queued/{message}")))
            .header("origin", f.origin())
            .header("cookie", &cookie)
            .send()
            .await?;
        assert_eq!(dismissed.status(), 204);
        assert!(listed(f, &cookie, id).await?.is_empty());
        // Sent again once the environment can start: a new turn, and nothing dropped remains.
        f.backend.fail_create.store(false, Ordering::SeqCst);
        let again = f
            .action(&path, &cookie, Some("again"), &json!({"text": "Start the work."}))
            .await?;
        assert_eq!(again.status(), 202);
        let _runtime = f.runtime(&conversation).await.map_err(|e| format!("the retry's runtime: {e}"))?;
        assert_eq!(f.stream(id, &cookie, 0).await.map_err(|e| format!("stream after the retry: {e}"))?.initial, SandboxState::Ready);
        // The retry may still be on its way out (waiting_for_slot) when read; nothing dropped remains.
        let after = listed(f, &cookie, id).await?;
        assert!(
            after.iter().all(|item| item["state"] != "dropped"),
            "{after:?}"
        );
        Ok(())
    })
    .await
}

/// The word for the last failed start as a stream that opens now is told; none when it isn't told of a failure.
async fn told_later(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
) -> Result<Option<Value>, Box<dyn std::error::Error>> {
    let mut stream = f.stream(id, cookie, 0).await?;
    if stream.initial != SandboxState::Failed {
        return Ok(None);
    }
    let (_, frame) = stream.next().await?;
    let frame = serde_json::to_value(&frame)?;
    assert_eq!(frame["type"], "error", "{frame}");
    Ok(Some(frame["cause"].clone()))
}

// TEST: GW-I-636
/// Why a start failed is one word, and the same everywhere: on the open page, on one that opens later, in the list a reload
/// reads, and after the gateway started again. The next failure has its own; a start that goes well leaves none.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_636_a_failed_start_says_why_everywhere_and_after_a_restart(
    pool: PgPool,
) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = &conversation.id;
        let path = format!("/api/v1/conversations/{id}/messages");
        for (key, exit, code, word) in [
            ("image", None, "sandbox_failed", json!("image")),
            (
                "settings",
                Some(2),
                "runtime_start_failed",
                json!("agent_settings"),
            ),
            (
                "answer",
                Some(3),
                "runtime_start_failed",
                json!("no_answer"),
            ),
            (
                "own-start",
                Some(126),
                "sandbox_failed",
                json!("environment"),
            ),
            ("other", Some(1), "runtime_start_failed", Value::Null),
        ] {
            f.backend
                .fail_create
                .store(exit.is_none(), Ordering::SeqCst);
            *f.backend.runtime_exit.lock().map_err(|_| "lock")? = exit;
            let mut open = f.stream(id, &cookie, 0).await?;
            let sent = f
                .action(&path, &cookie, Some(key), &json!({"text": key}))
                .await?;
            assert_eq!(sent.status(), 202);
            let heard = loop {
                let (_, frame) = open.next().await?;
                let frame = serde_json::to_value(&frame)?;
                // The stream itself opens with the failure before this one.
                if frame["type"] == "message.queue" {
                    return Err(format!("{key}: the queue came before the failure").into());
                }
                if frame["type"] == "error" && frame["code"] == code && frame["cause"] == word {
                    break frame;
                }
            };
            assert_eq!(heard["retryable"], true);
            for restarted in [false, true] {
                if restarted {
                    f.restart().await?;
                }
                assert_eq!(
                    told_later(f, &cookie, id).await?,
                    Some(word.clone()),
                    "{key}, restarted: {restarted}"
                );
                let items = listed(f, &cookie, id).await?;
                let item = items.last().ok_or("the dropped message")?;
                assert_eq!(
                    (&item["text"], &item["state"]),
                    (&json!(key), &json!("dropped"))
                );
                assert_eq!(
                    (&item["reason"], &item["cause"]),
                    (&json!(code), &word),
                    "{key}"
                );
            }
        }
        f.backend.fail_create.store(false, Ordering::SeqCst);
        *f.backend.runtime_exit.lock().map_err(|_| "lock")? = None;
        let sent = f
            .action(&path, &cookie, Some("well"), &json!({"text": "well"}))
            .await?;
        assert_eq!(sent.status(), 202);
        let _runtime = f.runtime(&conversation).await?;
        assert_eq!(told_later(f, &cookie, id).await?, None);
        Ok(())
    })
    .await
}

/// The newest message as the list has it: its text, state, reason and cause.
async fn newest(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
) -> Result<[Value; 4], Box<dyn std::error::Error>> {
    let items = listed(f, cookie, id).await?;
    let item = items.last().ok_or("no message is listed")?;
    Ok(["text", "state", "reason", "cause"].map(|field| item[field].clone()))
}

// TEST: GW-I-654
/// A message whose environment didn't start ends whatever the database thinks of the reason: one that refuses the cause gets
/// the failure without it, one that refuses the code too gets the oldest code. And words that this version doesn't know, stored
/// by a later one, are taken and read as a failure without a cause.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_654_a_failure_whose_cause_cannot_be_stored_still_ends_the_message(
    pool: PgPool,
) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = &conversation.id;
        let path = format!("/api/v1/conversations/{id}/messages");
        *f.backend.runtime_exit.lock().map_err(|_| "lock")? = Some(3);
        for (key, narrow, code) in [
            ("no-cause", "execution_cause IS NULL", "runtime_start_failed"),
            ("no-code", "execution_error = 'sandbox_failed'", "sandbox_failed"),
        ] {
            // NOT VALID: it holds for what is written from now on.
            let narrow = format!("ALTER TABLE idempotency ADD CONSTRAINT narrow CHECK ({narrow}) NOT VALID");
            sqlx::query(sqlx::AssertSqlSafe(narrow)).execute(&f.pool).await?;
            let sent = f
                .action(&path, &cookie, Some(key), &json!({"text": key}))
                .await?;
            assert_eq!(sent.status(), 202);
            let deadline = tokio::time::Instant::now() + support::liveness();
            loop {
                let now = newest(f, &cookie, id).await?;
                if now[1] == "dropped" {
                    assert_eq!((&now[0], &now[2]), (&json!(key), &json!(code)));
                    break;
                }
                assert!(tokio::time::Instant::now() < deadline, "{key} still waits: {now:?}");
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            // Nothing in memory helps after a restart: the page says today's words.
            f.restart().await?;
            assert_eq!(
                newest(f, &cookie, id).await?,
                [json!(key), json!("dropped"), json!(code), Value::Null]
            );
            assert_eq!(told_later(f, &cookie, id).await?, Some(Value::Null), "{key}");
            sqlx::query("ALTER TABLE idempotency DROP CONSTRAINT narrow")
                .execute(&f.pool)
                .await?;
        }
        sqlx::query("UPDATE idempotency SET execution_error='a_later_code', execution_cause='a_later_word' WHERE key='no-code'")
            .execute(&f.pool)
            .await?;
        assert_eq!(
            newest(f, &cookie, id).await?,
            [json!("no-code"), json!("dropped"), json!("sandbox_failed"), Value::Null]
        );
        assert_eq!(told_later(f, &cookie, id).await?, Some(Value::Null));
        Ok(())
    })
    .await
}
