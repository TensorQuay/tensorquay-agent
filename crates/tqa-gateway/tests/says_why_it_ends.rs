//! GW-I-642 to GW-I-644, GW-I-648, GW-I-690: a task whose environment ends again and again says why, for the causes that can be told apart (it
//! ran out of memory; its history is over the runtime's limit), on the open page and on one that opens later; and the start after one that died takes the environment's current image.
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult};
use tqa_gateway::Conversation;
use tqa_sandbox::SandboxBackend;
use tqa_types::{ConversationId, Event, SandboxState, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const OLD: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const NEW: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";

fn template(image: &str) -> String {
    format!(
        "[[templates]]\nname='workstation'\ndisplay_name='W'\nimage='{image}'\ncapabilities=['shell']\ndefault=true\n"
    )
}

fn started(run: &str) -> Result<ServerFrame> {
    Ok(ServerFrame::Event {
        seq: 1.into(),
        run_id: Some(run.parse()?),
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event: Event::RunStarted {
            run_id: run.parse()?,
        },
    })
}

/// An error frame's code, which every page knows, with the cause beside it, and its text; none for another frame.
fn failure(frame: &ServerFrame) -> Result<Option<(String, String)>> {
    let ServerFrame::Error { code, message, .. } = frame else {
        return Ok(None);
    };
    let said = match serde_json::to_value(frame)?["cause"].as_str() {
        Some(cause) => format!("{code}+{cause}"),
        None => code.to_string(),
    };
    Ok(Some((said, message.clone())))
}

/// The failure that a page opened now is told, code and text; none when it isn't told of one.
async fn told_later(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
) -> Result<Option<(String, String)>> {
    let mut stream = f.stream(id, cookie, 0).await?;
    if stream.initial != SandboxState::Failed {
        return Ok(None);
    }
    // Its history comes before or after the notice.
    for _ in 0..8 {
        if let Some(failure) = failure(&stream.next().await?.1)? {
            return Ok(Some(failure));
        }
    }
    Err("failed, and no word of why".into())
}

async fn creates_reach(f: &Fixture, count: usize) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while f.backend.creates.load(Ordering::SeqCst) < count {
            // Whoever waits for the clock looks again: a loss is noticed on such a look.
            f.clock.changes();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    Ok(())
}

/// Takes the task's environment away once its worker has it as running: passes of the worker over it, as only they ask the
/// engine for its address again and again. Taken away between its registration and the worker's first pass, which a loaded
/// machine stretches, it is a start that failed, never a loss, and the page is told that instead (found on 29 Dec 2026).
async fn lose(f: &Fixture) -> TestResult {
    let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
    let asked = || -> Result<usize> {
        let asked = f.backend.address_asked.lock().map_err(|_| "lock")?;
        Ok(asked.get(&lost.id).copied().unwrap_or_default())
    };
    let before = asked()?;
    tokio::time::timeout(support::liveness(), async {
        while asked()? < before + 3 {
            f.clock.changes();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| "the worker never took the environment as running")??;
    f.backend.lose(&lost).await?;
    Ok(())
}

/// Reads until the page is told that the environment is gone: its delay counts from then.
async fn gone(stream: &mut support::stream::Stream) -> TestResult {
    for _ in 0..64 {
        let (_, frame) = stream
            .next()
            .await
            .map_err(|error| format!("waiting for the word of the loss: {error}"))?;
        if let ServerFrame::SessionReady { sandbox, .. } = frame
            && sandbox.state == SandboxState::Destroyed
        {
            return Ok(());
        }
    }
    Err("the page wasn't told of the loss".into())
}

/// Loses the task's environment five times, each ending with `end`, and answers with what the open page is told.
async fn given_up(
    f: &Fixture,
    cookie: &str,
    task: &Conversation,
    end: (i32, bool),
) -> Result<(String, String)> {
    let mut runtime = f.runtime(task).await?;
    let mut stream = f.stream(&task.id, cookie, 0).await?;
    runtime.send(&started("r-1")?).await?;
    f.until_sequence(&task.id, 1).await?;
    f.clock.freeze();
    f.clock.observed().await?;
    *f.backend.last_end.lock().map_err(|_| "lock")? = Some(end);
    for delay in [0, 5, 15, 45] {
        let created = f.backend.creates.load(Ordering::SeqCst);
        lose(f).await?;
        drop(runtime);
        f.clock.observed().await?;
        gone(&mut stream).await?;
        f.clock.advance(Duration::from_secs(delay));
        creates_reach(f, created + 1).await?;
        f.forget_runtime(&task.id)?;
        runtime = f.runtime(task).await?;
        f.clock.observed().await?;
    }
    lose(f).await?;
    drop(runtime);
    f.clock.observed().await?;
    for _ in 0..64 {
        if let Some(failure) = failure(&stream.next().await?.1)? {
            f.until_released(&task.id).await?;
            return Ok(failure);
        }
    }
    Err("the page was never told".into())
}

// TEST: GW-I-642
/// Killed for its memory, and only then, is said as memory: the engine's own word and the exit code together. Killed without
/// that word is said as a kill, most likely for its memory, as the engine can miss it (found on 27 December 2026). The history's
/// limit is the runtime's own exit. Everything else keeps the general words, and none of them guesses at the storage.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_642_a_task_whose_environment_keeps_ending_says_why(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut tasks = Vec::new();
        for (end, code, says) in [
            ((137, true), "sandbox_failed+memory", "memory"),
            ((5, false), "sandbox_failed+history", "history"),
            ((137, false), "sandbox_failed+killed", "most likely"),
            // The engine's word is about any process: a command that was killed is not the environment's end.
            ((1, true), "sandbox_failed", "send a message"),
        ] {
            let task = f.conversation(owner.id).await?;
            let (heard, message) = given_up(f, &cookie, &task, end).await?;
            assert_eq!(heard, code, "{end:?}: {message}");
            assert!(message.contains(says), "{end:?}: {message}");
            assert!(!message.contains("storage"), "{end:?}: {message}");
            tasks.push((task.id, code, says));
        }
        *f.backend.last_end.lock().map_err(|_| "lock")? = None;
        for (id, code, says) in &tasks {
            let (heard, message) = told_later(f, &cookie, id)
                .await?
                .ok_or("a page opened later is told nothing")?;
            assert_eq!(heard, *code);
            assert!(message.to_lowercase().contains(says), "{message}");
            // No message waited: it was a run that ended.
            assert!(!message.contains("last message"), "{message}");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-643
/// A message whose environment ends before it begins keeps the reason with it, for its card; a start that goes well leaves none.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_643_a_message_whose_environment_ended_at_its_start_says_why(
    pool: PgPool,
) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let path = format!("/api/v1/conversations/{}/messages", task.id);
        for (key, end, cause) in [
            ("memory", (137, true), Some("memory")),
            ("history", (5, false), Some("history")),
            ("other", (1, false), None),
        ] {
            *f.backend.last_end.lock().map_err(|_| "lock")? = Some(end);
            *f.backend.runtime_exit.lock().map_err(|_| "lock")? = Some(end.0);
            let sent = f
                .action(&path, &cookie, Some(key), &json!({"text": key}))
                .await?;
            assert_eq!(sent.status(), 202);
            f.until_released(&task.id).await?;
            for restarted in [false, true] {
                if restarted {
                    f.restart().await?;
                }
                let listed: Value = f
                    .get(&format!("{path}/queued"), &cookie)
                    .await?
                    .json()
                    .await?;
                // The cause is stored with the message, so a restarted gateway says it too (GW-I-636).
                let last = listed["items"]
                    .as_array()
                    .and_then(|items| items.last())
                    .ok_or_else(|| format!("{key} isn't listed: {listed}"))?;
                assert_eq!(
                    (&last["text"], &last["state"], &last["reason"]),
                    (
                        &json!(key),
                        &json!("dropped"),
                        &json!("runtime_start_failed")
                    ),
                    "restarted: {restarted}"
                );
                assert_eq!(last["cause"], json!(cause), "restarted: {restarted}");
                let told = told_later(f, &cookie, &task.id).await?;
                let code = cause.map_or_else(
                    || "runtime_start_failed".to_owned(),
                    |cause| format!("runtime_start_failed+{cause}"),
                );
                assert_eq!(told.map(|(code, _)| code), Some(code));
            }
        }
        *f.backend.last_end.lock().map_err(|_| "lock")? = None;
        *f.backend.runtime_exit.lock().map_err(|_| "lock")? = None;
        let sent = f
            .action(&path, &cookie, Some("well"), &json!({"text": "well"}))
            .await?;
        assert_eq!(sent.status(), 202);
        let _runtime = f.runtime(&task).await?;
        assert_eq!(told_later(f, &cookie, &task.id).await?, None);
        Ok(())
    })
    .await
}

// TEST: GW-I-690
/// An environment that something outside killed (137) and of which the engine doesn't say that it was the memory: the engine
/// can miss that (found on 27 December 2026). The card and the notice name the kill, never that the agent didn't start:
/// it may have been at work already, and a second try may end the same way.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_690_a_message_whose_environment_was_killed_is_told_so(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let path = format!("/api/v1/conversations/{}/messages", task.id);
        *f.backend.last_end.lock().map_err(|_| "lock")? = Some((137, false));
        *f.backend.runtime_exit.lock().map_err(|_| "lock")? = Some(137);
        let sent = f
            .action(&path, &cookie, Some("killed"), &json!({"text": "Killed"}))
            .await?;
        assert_eq!(sent.status(), 202);
        f.until_released(&task.id).await?;
        let (code, message) = told_later(f, &cookie, &task.id)
            .await?
            .ok_or("a page opened later is told nothing")?;
        assert!(!message.contains("before it started"), "{message}");
        assert!(message.contains("memory"), "the likely cause: {message}");
        // The stored code is the one that every page knows; the cause stands beside it.
        assert_eq!(code, "runtime_start_failed+killed", "{message}");
        assert_eq!(
            unsent(f, &cookie, &task.id).await?,
            [(json!("Killed"), json!("killed"))]
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-726
/// The same after the gateway has started again: the word is read back from the store, where nobody remembers the start.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_726_a_killed_environment_is_still_named_so_after_a_restart(
    pool: PgPool,
) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let path = format!("/api/v1/conversations/{}/messages", task.id);
        *f.backend.last_end.lock().map_err(|_| "lock")? = Some((137, false));
        *f.backend.runtime_exit.lock().map_err(|_| "lock")? = Some(137);
        let sent = f
            .action(&path, &cookie, Some("killed"), &json!({"text": "Killed"}))
            .await?;
        assert_eq!(sent.status(), 202);
        f.until_released(&task.id).await?;
        f.restart().await?;
        let (_, cookie) = f.login("admin@example.invalid").await?;
        assert_eq!(
            unsent(f, &cookie, &task.id).await?,
            [(json!("Killed"), json!("killed"))]
        );
        let told = told_later(f, &cookie, &task.id).await?;
        assert_eq!(
            told.map(|(code, _)| code).as_deref(),
            Some("runtime_start_failed+killed")
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-644
/// A run that is still open keeps its image (GW-I-087), until a start for it has died: the next one takes the current image, so
/// an update that cures the environment reaches the task without a Stop.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_644_the_start_after_one_that_died_takes_the_current_image(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_restarting_with(
        pool,
        None,
        &template(OLD),
        async |f| {
            let (owner, cookie) = f.admin().await?;
            let task = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&task).await?;
            runtime.send(&started("r-1")?).await?;
            f.until_sequence(&task.id, 1).await?;
            f.clock.freeze();
            f.clock.observed().await?;
            // The update comes while its environment runs, which goes on; then it is lost, and its replacement dies at its start.
            let updated = sqlx::query(
                "UPDATE templates SET image=$1,version=version+1 WHERE name='workstation'",
            )
            .bind(NEW)
            .execute(&f.pool)
            .await?;
            assert_eq!(updated.rows_affected(), 1);
            *f.backend.runtime_exit.lock().map_err(|_| "lock")? = Some(1);
            let path = format!("/api/v1/conversations/{}/messages", task.id);
            let image = |f: &Fixture| f.backend.created(&task.id).map(|(image, _)| image);
            let created = f.backend.creates.load(Ordering::SeqCst);
            lose(f).await?;
            drop(runtime);
            tokio::time::timeout(support::liveness(), async {
                while f.backend.creates.load(Ordering::SeqCst) <= created {
                    f.clock.advance(Duration::from_secs(5));
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .map_err(|_| "the lost one was never replaced")?;
            assert_eq!(image(f).as_deref(), Some(OLD), "one loss keeps the image");
            f.until_released(&task.id)
                .await
                .map_err(|error| format!("the dead one is given up: {error}"))?;
            *f.backend.runtime_exit.lock().map_err(|_| "lock")? = None;
            f.forget_runtime(&task.id)?;
            let sent = f
                .action(&path, &cookie, Some("two"), &json!({"text": "And now?"}))
                .await?;
            assert_eq!(sent.status(), 202);
            let _runtime = f
                .runtime(&task)
                .await
                .map_err(|error| format!("the next start: {error}"))?;
            assert_eq!(image(f).as_deref(), Some(NEW), "the next start");
            Ok(())
        },
    ))
    .await
}

/// Each message that wasn't sent, in the order written, with the cause that its card names.
async fn unsent(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<(Value, Value)>> {
    let path = format!("/api/v1/conversations/{id}/messages/queued");
    let listed: Value = f.get(&path, cookie).await?.json().await?;
    let items = listed["items"].as_array().ok_or("no list")?;
    Ok(items
        .iter()
        .filter(|item| item["state"] == "dropped")
        .map(|item| (item["text"].clone(), item["cause"].clone()))
        .collect())
}

// TEST: GW-I-648
/// A message that wasn't sent keeps its cause while the environment starts for the next one, also once that has registered:
/// one that runs out of memory over its history registers first. Without it the card went back to "choose another
/// environment" for minutes (found on 26 December 2026).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_648_an_unsent_message_keeps_its_cause_through_the_next_start(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let path = format!("/api/v1/conversations/{}/messages", task.id);
        *f.backend.last_end.lock().map_err(|_| "lock")? = Some((137, true));
        *f.backend.runtime_exit.lock().map_err(|_| "lock")? = Some(137);
        let sent = f
            .action(&path, &cookie, Some("one"), &json!({"text": "one"}))
            .await?;
        assert_eq!(sent.status(), 202);
        f.until_released(&task.id).await?;
        let kept = vec![(json!("one"), json!("memory"))];
        assert_eq!(unsent(f, &cookie, &task.id).await?, kept, "it failed");

        *f.backend.runtime_exit.lock().map_err(|_| "lock")? = None;
        let created = f.backend.creates.load(Ordering::SeqCst);
        let sent = f
            .action(&path, &cookie, Some("two"), &json!({"text": "two"}))
            .await?;
        assert_eq!(sent.status(), 202);
        creates_reach(f, created + 1)
            .await
            .map_err(|error| format!("the second message's start: {error}"))?;
        assert_eq!(unsent(f, &cookie, &task.id).await?, kept, "the next starts");
        let runtime = f
            .runtime_of_sandbox(&task.id)
            .await
            .map_err(|error| format!("its runtime: {error}"))?;
        assert_eq!(unsent(f, &cookie, &task.id).await?, kept, "it registered");

        // Lost, and the replacement starts: still the same task without memory.
        f.clock.freeze();
        f.clock.observed().await?;
        lose(f).await?;
        drop(runtime);
        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < created + 2 {
                f.clock.advance(Duration::from_secs(5));
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| "the lost one was never replaced")?;
        assert_eq!(unsent(f, &cookie, &task.id).await?, kept, "it was lost");
        // The kept cause is the old message's, never the new start's: a page opened now is told of no failure.
        let _runtime = f
            .runtime_of_sandbox(&task.id)
            .await
            .map_err(|error| format!("the replacement's runtime: {error}"))?;
        assert_eq!(told_later(f, &cookie, &task.id).await?, None);
        Ok(())
    })
    .await
}
