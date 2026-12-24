//! GW-I-593: a sandbox is asked to go for another task's sake (a hand-over, an eviction) or by an administrator's Stop a
//! moment after it was chosen. If it is gone by then, the ask is dropped: found on 24 Dec 2026 (GW-I-251 on a slow
//! machine), it stayed with the task and ended the task's next sandbox as soon as that one was made.
#[path = "support/fixture.rs"]
mod support;

use serde_json::json;
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Two places for one person, and an idle time far beyond the test: only an eviction makes room.
const TWO: &str = "[sandbox]\nidle_seconds=3600\nmax_live=6\n[admission]\nslots=2\nper_user=2";

fn event(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

async fn message(f: &Fixture, cookie: &str, id: &ConversationId, key: &str) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    let sent = f
        .action(&path, cookie, Some(key), &json!({"text": key}))
        .await?;
    assert_eq!(sent.status(), 202, "{key}");
    Ok(())
}

/// Waits for `condition`, asked again every few milliseconds.
async fn until(what: &str, condition: impl AsyncFn() -> Result<bool>) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while !condition().await? {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| format!("never: {what}"))?
}

/// The phase of the task's sandbox, `None` without one.
async fn phase(f: &Fixture, id: &ConversationId) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT phase FROM sandbox_instances WHERE conversation_id=$1")
            .bind(Uuid::parse_str(id.as_str())?)
            .fetch_optional(&f.pool)
            .await?,
    )
}

/// The runtime of the sandbox the task has now, as soon as one is there that the gateway lets in, and the message it is
/// given first.
async fn given(f: &Fixture, id: &ConversationId) -> Result<(Runtime, String)> {
    tokio::time::timeout(support::liveness(), async {
        loop {
            if f.backend.list_conversations().await?.contains(id)
                && let Ok(Ok(mut runtime)) =
                    tokio::time::timeout(Duration::from_secs(2), f.runtime_of_sandbox(id)).await
                && let Ok(Some(ClientFrame::UserMessage { text, .. })) =
                    runtime.try_action(Duration::from_secs(2)).await
            {
                return Ok((runtime, text));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "no sandbox of the task was given its message")?
}

/// The runtime journals the message it was given at `seq`, runs `run` on it, and ends that when `ends`.
async fn runs(runtime: &mut Runtime, seq: u64, run: &str, ends: bool) -> TestResult {
    let taken = Event::MessageUser {
        text: run.into(),
        attachments: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
    };
    let run_id = || run.parse();
    runtime.send(&event(seq, taken)).await?;
    let started = Event::RunStarted { run_id: run_id()? };
    runtime.send(&event(seq + 1, started)).await?;
    if ends {
        let done = Event::RunCompleted { run_id: run_id()? };
        runtime.send(&event(seq + 2, done)).await?;
    }
    Ok(())
}

/// The states of the task's messages and Stops in the order they came, as `messages:delivered`.
async fn states(f: &Fixture, id: &ConversationId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT regexp_replace(route, '.*/', '') || ':' || execution_status FROM idempotency \
         WHERE conversation_id=$1 ORDER BY ordinal",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_all(&f.pool)
    .await?)
}

/// Two tasks on one workspace: the first runs, a message to the second waits for the workspace, and then one to the
/// first. The run ends, and the first task's sandbox goes for the second's sake. With `late`, a pass that found it still
/// there asks for it only once it is gone; with `stop`, the person presses Stop on the first task in that moment. Then the
/// second task has its turn, and the first is given its message. How many sandboxes the first task got after its first
/// one, and the states of its messages and Stops.
async fn hand_over(f: &Fixture, late: bool, stop: bool) -> Result<(usize, Vec<String>)> {
    let (_, cookie) = f.admin().await?;
    let workspace: serde_json::Value = f
        .action(
            "/api/v1/workspaces",
            &cookie,
            None,
            &json!({"name": "Shared"}),
        )
        .await?
        .json()
        .await?;
    let mut tasks = Vec::new();
    for key in ["first", "second"] {
        let body = json!({"title": key, "model_route": "local", "workspace_id": workspace["id"]});
        let task: serde_json::Value = f
            .action("/api/v1/conversations", &cookie, Some(key), &body)
            .await?
            .json()
            .await?;
        tasks.push(task["id"].as_str().ok_or("id")?.parse::<ConversationId>()?);
    }
    let [first, second] = &tasks[..] else {
        return Err("two tasks".into());
    };
    message(f, &cookie, first, "one").await?;
    let (mut runtime, _) = given(f, first).await?;
    runs(&mut runtime, 1, "one", false).await?;
    f.until_sequence(first, 2).await?;
    message(f, &cookie, second, "two").await?;
    message(f, &cookie, first, "three").await?;
    f.backend.hold_destroy.store(true, Ordering::SeqCst);
    let run_id = "one".parse()?;
    runtime
        .send(&event(3, Event::RunCompleted { run_id }))
        .await?;
    until("the first task's sandbox is being removed", async || {
        Ok(f.backend.destroys.load(Ordering::SeqCst) == 1)
    })
    .await?;
    let hold = if late {
        let hold = f.gateway.sandboxes().hold_next_ask();
        tokio::time::timeout(support::liveness(), hold.reached())
            .await
            .map_err(|_| "no pass asked for the sandbox again")?;
        Some(hold)
    } else {
        None
    };
    f.backend.hold_destroy.store(false, Ordering::SeqCst);
    f.backend.release_destroy.notify_waiters();
    until("the first task's sandbox is gone", async || {
        Ok(phase(f, first).await?.is_none())
    })
    .await?;
    // The task's place in the table is there again, as its waiting message asks for a sandbox at once.
    drop(f.gateway.sandboxes().hold_slot_for_test(first)?);
    if stop {
        let path = format!("/api/v1/conversations/{first}/runs/one/cancel");
        let stopped = f.action(&path, &cookie, Some("stop"), &json!({})).await?;
        assert_eq!(stopped.status(), 202, "the Stop");
    }
    if let Some(hold) = hold {
        hold.release();
    }
    let (mut runtime, text) = given(f, second).await?;
    assert_eq!(text, "two");
    runs(&mut runtime, 1, "two", true).await?;
    let (mut runtime, text) = given(f, first).await?;
    assert_eq!(text, "three");
    runs(&mut runtime, 4, "three", true).await?;
    f.until_sequence(first, 6).await?;
    let settled = async || {
        Ok(!states(f, first)
            .await?
            .iter()
            .any(|s| s.ends_with("ing") || s.ends_with("queued")))
    };
    until("the first task's messages are settled", settled).await?;
    Ok((f.backend.creates_of(first) - 1, states(f, first).await?))
}

// TEST: GW-I-593
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_593_a_hand_over_asked_too_late_ends_no_later_sandbox(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (made, states) = hand_over(f, true, false).await?;
        assert_eq!(states, ["messages:delivered", "messages:delivered"]);
        assert_eq!(made, 1, "sandboxes for the first task's waiting message");
        Ok(())
    })
    .await
}

// TEST: GW-I-593
/// The Stop of the run that had ended reaches the next runtime, as at a hand-over in time, and takes no message with it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_593_a_stop_pressed_just_then_changes_nothing(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (made, states) = hand_over(f, true, true).await?;
        assert_eq!((made, states), (1, stopped_in_time()));
        Ok(())
    })
    .await
}

/// What a Stop at a hand-over in time leaves.
fn stopped_in_time() -> Vec<String> {
    [
        "messages:delivered",
        "messages:delivered",
        "cancel:delivered",
    ]
    .map(str::to_owned)
    .to_vec()
}

// TEST: GW-I-593
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_593_a_stop_pressed_at_a_hand_over_in_time(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (made, states) = hand_over(f, false, true).await?;
        assert_eq!((made, states), (1, stopped_in_time()));
        Ok(())
    })
    .await
}

/// A task of `owner` with a sandbox whose one run has ended: idle.
async fn idle(f: &Fixture, owner: Uuid, run: &str) -> Result<(ConversationId, Runtime)> {
    let task = f.conversation(owner).await?;
    let mut runtime = f.runtime(&task).await?;
    runs(&mut runtime, 1, run, true).await?;
    f.until_sequence(&task.id, 3).await?;
    Ok((task.id, runtime))
}

/// An administrator's Stop of the task's sandbox.
async fn stop(f: &Fixture, cookie: &str, id: &ConversationId, key: &str) -> TestResult {
    let path = format!("/api/v1/admin/sandboxes/{id}/stop");
    let stopped = f.action(&path, cookie, Some(key), &json!({})).await?;
    assert_eq!(stopped.status(), 202, "{key}");
    Ok(())
}

/// The task's idle sandbox is stopped, and a message brings it a new one.
async fn comes_back(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    stop(f, cookie, id, "in-time").await?;
    until("the stopped sandbox is gone", async || {
        Ok(phase(f, id).await?.is_none())
    })
    .await?;
    message(f, cookie, id, "again").await?;
    until("the message brings a new sandbox", async || {
        Ok(phase(f, id).await?.as_deref() == Some("live"))
    })
    .await
}

// TEST: GW-I-593
/// The sandbox chosen to make room is gone, and its task has a new one, when it is asked to go. Another idle one goes
/// instead, in the same moment: an eviction that came to nothing holds none back.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_593_an_eviction_asked_too_late_takes_another_at_once(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, TWO, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (chosen, _one) = idle(f, owner.id, "one").await?;
        let (other, _two) = idle(f, owner.id, "two").await?;
        let hold = f.gateway.sandboxes().hold_next_ask();
        let waiter = f.conversation(owner.id).await?.id;
        message(f, &cookie, &waiter, "waits").await?;
        tokio::time::timeout(support::liveness(), hold.reached())
            .await
            .map_err(|_| "nothing was chosen to make room")?;
        comes_back(f, &cookie, &chosen).await?;
        hold.release();
        let (_runtime, text) = given(f, &chosen).await?;
        assert_eq!(text, "again");
        let (_runtime, text) = given(f, &waiter).await?;
        assert_eq!(text, "waits");
        assert_eq!(
            phase(f, &other).await?,
            None,
            "the other idle one made room"
        );
        assert_eq!(
            f.backend.creates_of(&chosen),
            2,
            "its first, and one for its message"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-593
/// The sandbox an administrator stops is gone, and its task has a new one, when the Stop asks for it: the Stop is
/// answered as done, and the new sandbox stays.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_593_an_administrators_stop_ends_no_later_sandbox(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, TWO, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (task, _one) = idle(f, owner.id, "one").await?;
        let hold = f.gateway.sandboxes().hold_next_ask();
        let late = async {
            tokio::time::timeout(support::liveness(), hold.reached())
                .await
                .map_err(|_| "the Stop never came to ask")?;
            comes_back(f, &cookie, &task).await?;
            hold.release();
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (stopped, moved) = tokio::join!(stop(f, &cookie, &task, "too-late"), late);
        moved?;
        stopped?;
        let (_runtime, text) = given(f, &task).await?;
        assert_eq!(text, "again");
        assert_eq!(
            f.backend.creates_of(&task),
            2,
            "its first, and one for its message"
        );
        Ok(())
    })
    .await
}
