//! The part of a task that its person left out (ADR-0048, protocol revision 19), as the gateway keeps it.
//! - GW-I-580: the choice stands with the task, and every turn from then on carries the whole list, whoever starts it: over
//!   a lost sandbox, a restarted gateway, and after everything was brought back.
//! - GW-I-582: a runtime below 19 can't read it. Its sandbox is replaced; if the new one is older too, the message is refused
//!   with its reason. It is never handed over without the choice, which would send exactly what was left out.
//!
//! The choice is written straight into the task's row here, as the route that makes it comes with a later step
//! (`conversations.left_out`: the list of parts, null for a task that never had one).
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{ClientFrame, ConversationId, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have handed over a turn it was going to hand over.
const QUIET: Duration = Duration::from_secs(1);

async fn choose(f: &Fixture, id: &ConversationId, parts: &Value) -> TestResult {
    let changed = sqlx::query("UPDATE conversations SET left_out=$2 WHERE id=$1")
        .bind(Uuid::parse_str(id.as_str())?)
        .bind(sqlx::types::Json(parts))
        .execute(&f.pool)
        .await?
        .rows_affected();
    assert_eq!(changed, 1, "the task's row");
    Ok(())
}

async fn send(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    let sent = f
        .action(&path, cookie, Some(text), &json!({"text": text}))
        .await?;
    assert_eq!(sent.status(), 202, "{text}");
    Ok(())
}

/// The next turn the runtime is given, which it answers with a whole short run; its text and what it says is left out.
async fn given(
    f: &Fixture,
    runtime: &mut Runtime,
    id: &ConversationId,
) -> Result<(String, Option<Value>)> {
    let frame = serde_json::to_value(runtime.answered(f, id).await?)?;
    assert_eq!(frame["type"], "user.message", "{frame}");
    let text = frame["text"].as_str().ok_or("text")?.to_owned();
    Ok((text, frame.get("left_out").cloned()))
}

/// Two answered turns; the part that holds the second (each is its message, its run's start and its end).
async fn two_turns(
    f: &Fixture,
    runtime: &mut Runtime,
    cookie: &str,
    id: &ConversationId,
) -> Result<Value> {
    for text in ["one", "two"] {
        send(f, cookie, id, text).await?;
        assert_eq!(given(f, runtime, id).await?, (text.to_owned(), None));
    }
    Ok(json!([{"from": 4, "through": 6}]))
}

/// The runtime of the sandbox the task has once `made` of them were made, announcing `revision`.
async fn sandbox(f: &Fixture, id: &ConversationId, made: usize, revision: u16) -> Result<Runtime> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        if f.backend.creates.load(Ordering::SeqCst) >= made
            && f.backend.list_conversations().await?.contains(id)
        {
            f.forget_runtime(id)?;
            if let Ok(runtime) = f.runtime_of_sandbox_at(id, revision).await {
                return Ok(runtime);
            }
        }
        if tokio::time::Instant::now() > deadline {
            return Err(format!("the task never got its sandbox number {made}").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// TEST: GW-I-580
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_580_every_turn_carries_the_choice_whoever_starts_it(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let part = two_turns(f, &mut runtime, &cookie, &task.id).await?;
        choose(f, &task.id, &part).await?;
        // The runtime writes only a changed one, so the gateway need not know what the journal holds (RT-I-100).
        for text in ["three", "four"] {
            send(f, &cookie, &task.id, text).await?;
            assert_eq!(
                given(f, &mut runtime, &task.id).await?,
                (text.to_owned(), Some(part.clone()))
            );
        }
        // A turn nobody typed: the task's own watcher printed a line.
        let woke = json!({"type":"event","seq":14,"run_id":null,"step":null,"ts":"2026-01-01T00:00:00Z",
            "event":{"type":"watcher.woke","watcher":"w1","lines":["a new order"],"left_out":0}});
        runtime
            .send_live(&serde_json::from_value::<ServerFrame>(woke)?)
            .await?;
        f.until_sequence(&task.id, 14).await?;
        let frame = serde_json::to_value(runtime.action().await?)?;
        assert_eq!(frame["origin"]["kind"], "watcher", "{frame}");
        assert_eq!(frame["left_out"], part, "{frame}");
        Ok(())
    })
    .await
}

// TEST: GW-I-580
/// Brought back is not the same as never chosen: the runtime has to hear the empty list, or it would go on leaving it out.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_580_brought_back_is_carried_as_an_empty_list(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let part = two_turns(f, &mut runtime, &cookie, &task.id).await?;
        for (text, now) in [("three", part), ("four", json!([])), ("five", json!([]))] {
            choose(f, &task.id, &now).await?;
            send(f, &cookie, &task.id, text).await?;
            assert_eq!(
                given(f, &mut runtime, &task.id).await?,
                (text.to_owned(), Some(now))
            );
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-580
/// The choice was made while the task had a sandbox; that one is lost, and the gateway is started again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_580_the_choice_outlives_the_sandbox_and_the_gateway(pool: PgPool) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let part = two_turns(f, &mut runtime, &cookie, &task.id).await?;
        choose(f, &task.id, &part).await?;
        let lost = f.backend.list().await?.pop().ok_or("no sandbox")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.restart().await?;
        let (_, cookie) = f.login("admin@example.invalid").await?;
        send(f, &cookie, &task.id, "three").await?;
        let mut runtime = sandbox(f, &task.id, 2, tqa_types::PROTOCOL_REVISION).await?;
        assert_eq!(
            given(f, &mut runtime, &task.id).await?,
            ("three".to_owned(), Some(part))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-580
/// The choice is read as the turn goes out, not as its message comes in: messages that waited behind a run follow the one
/// made after it, once for the turn they go out in together.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_580_a_turn_follows_the_choice_as_it_stands_when_it_goes(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let part = two_turns(f, &mut runtime, &cookie, &task.id).await?;
        runtime
            .send(&event(7, &json!({"type":"run.started","run_id":"r-7"}))?)
            .await?;
        f.until_sequence(&task.id, 7).await?;
        for text in ["three", "four"] {
            send(f, &cookie, &task.id, text).await?;
        }
        choose(f, &task.id, &part).await?;
        runtime
            .send(&event(8, &json!({"type":"run.completed","run_id":"r-7"}))?)
            .await?;
        let frame = serde_json::to_value(runtime.action().await?)?;
        let text = frame["text"].as_str().unwrap_or_default();
        assert!(text.contains("three") && text.contains("four"), "{frame}");
        assert_eq!(frame["left_out"], part, "{frame}");
        Ok(())
    })
    .await
}

/// A task whose sandbox runs a runtime of revision 18, with two answered turns and the second left out; then its person
/// writes "three". The old runtime must be given nothing.
async fn old_runtime(f: &Fixture) -> Result<(String, ConversationId, Value)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let mut old = f.runtime_at(&task.id, 18).await?;
    let part = two_turns(f, &mut old, &cookie, &task.id).await?;
    choose(f, &task.id, &part).await?;
    send(f, &cookie, &task.id, "three").await?;
    // Its link ends as its sandbox is replaced; until then nothing comes.
    if let Ok(Some(ClientFrame::UserMessage { text, .. })) = old.try_action(QUIET).await {
        return Err(format!("a runtime below 19 was given {text:?}").into());
    }
    Ok((cookie, task.id, part))
}

// TEST: GW-I-582
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_582_a_sandbox_too_old_for_the_choice_is_replaced(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, id, part) = old_runtime(f).await?;
        let mut runtime = sandbox(f, &id, 2, 19).await?;
        assert_eq!(
            given(f, &mut runtime, &id).await?,
            ("three".to_owned(), Some(part))
        );
        assert_eq!(
            f.backend.destroys.load(Ordering::SeqCst),
            1,
            "replaced once"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-582
/// The new sandbox is as old: replacing it again can't help. The person reads why the message didn't go, with its text to
/// send again, and the task isn't stuck.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_582_a_message_no_runtime_can_follow_is_refused_with_its_reason(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, _) = old_runtime(f).await?;
        let mut still_old = sandbox(f, &id, 2, 18).await?;
        assert!(
            still_old.try_action(QUIET).await?.is_none(),
            "a runtime below 19 was given a turn"
        );
        let path = format!("/api/v1/conversations/{id}/messages/queued");
        let listed: Value = f.get(&path, &cookie).await?.json().await?;
        let item = listed["items"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["text"] == "three"))
            .ok_or_else(|| format!("the message is gone without a word: {listed}"))?;
        assert_eq!(item["state"], "dropped", "{item}");
        // A reason that a page of 18.6 knows, and the true cause beside it.
        assert_eq!(
            (&item["reason"], &item["cause"]),
            (&json!("sandbox_failed"), &json!("too_old")),
            "{item}"
        );
        assert_eq!(
            (
                f.backend.creates.load(Ordering::SeqCst),
                f.backend.destroys.load(Ordering::SeqCst)
            ),
            (2, 1),
            "replaced once, not again and again"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-582
/// The environment's image says that it is too old: no sandbox is made that could only end while it starts, and the reason is
/// the true one. Once an administrator has rebuilt it, the same task goes on.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_582_an_image_too_old_for_the_choice_makes_no_sandbox(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        f.backend.image_revision.store(18, Ordering::SeqCst);
        let (cookie, id, part) = old_runtime(f).await?;
        let path = format!("/api/v1/conversations/{id}/messages/queued");
        let deadline = tokio::time::Instant::now() + support::liveness();
        let item = loop {
            let listed: Value = f.get(&path, &cookie).await?.json().await?;
            let item = listed["items"][0].clone();
            if item["state"] == "dropped" {
                break item;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "never refused: {listed}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(
            (&item["text"], &item["reason"], &item["cause"]),
            (&json!("three"), &json!("sandbox_failed"), &json!("too_old"))
        );
        assert_eq!(
            f.backend.creates.load(Ordering::SeqCst),
            1,
            "only the first one"
        );
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        // A task without a choice isn't asked: its environment serves it as before.
        let (owner, _) = f.member("other@example.invalid").await?;
        let other = f.conversation(owner.id).await?;
        f.runtime_at(&other.id, 18).await?;
        // Rebuilt: the task's next message goes, with the choice.
        let made = f.backend.creates.load(Ordering::SeqCst) + 1;
        f.backend.image_revision.store(19, Ordering::SeqCst);
        send(f, &cookie, &id, "four").await?;
        let mut runtime = sandbox(f, &id, made, 19).await?;
        assert_eq!(
            given(f, &mut runtime, &id).await?,
            ("four".to_owned(), Some(part))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-582
/// A task that never had a choice goes on with its old sandbox, as before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_582_without_a_choice_an_older_sandbox_stays(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut old = f.runtime_at(&task.id, 18).await?;
        for text in ["one", "two", "three"] {
            send(f, &cookie, &task.id, text).await?;
            assert_eq!(given(f, &mut old, &task.id).await?, (text.to_owned(), None));
        }
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        Ok(())
    })
    .await
}

/// An event of the task, as its runtime journals it.
fn event(seq: u64, event: &Value) -> Result<ServerFrame> {
    Ok(serde_json::from_value(json!({
        "type":"event","seq":seq,"run_id":null,"step":null,"ts":"2026-01-01T00:00:00Z","event":event
    }))?)
}

// TEST: GW-I-582
/// Everything is back, but the journal holds the choice for good: a runtime below 19 doesn't know that event, so it still
/// gets no message.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_582_a_journal_with_a_choice_is_never_an_older_runtimes(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let part = two_turns(f, &mut runtime, &cookie, &task.id).await?;
        // As a runtime at 19 leaves the journal: the choice, and later that nothing is left out.
        for (seq, parts) in [(7, part), (8, json!([]))] {
            runtime
                .send(&event(
                    seq,
                    &json!({"type":"history.left_out","parts":parts}),
                )?)
                .await?;
        }
        f.until_sequence(&task.id, 8).await?;
        choose(f, &task.id, &json!([])).await?;
        let lost = f.backend.list().await?.pop().ok_or("no sandbox")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        send(f, &cookie, &task.id, "three").await?;
        let mut old = sandbox(f, &task.id, 2, 18).await?;
        if let Ok(Some(ClientFrame::UserMessage { text, .. })) = old.try_action(QUIET).await {
            return Err(format!("a runtime below 19 was given {text:?}").into());
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-582
/// The choice was taken back before any turn carried it: the journal never heard of it, so an older runtime goes on, and is
/// sent no field that it can't read.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_582_a_choice_taken_back_unsent_leaves_an_older_sandbox_alone(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut old = f.runtime_at(&task.id, 18).await?;
        let part = two_turns(f, &mut old, &cookie, &task.id).await?;
        choose(f, &task.id, &part).await?;
        choose(f, &task.id, &json!([])).await?;
        send(f, &cookie, &task.id, "three").await?;
        assert_eq!(
            given(f, &mut old, &task.id).await?,
            ("three".to_owned(), None)
        );
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        Ok(())
    })
    .await
}
