//! Turns of the gateway's own that went with an environment that didn't start, where they must not go again, or not before
//! others (found in review on 1 Jan 2027):
//! - GW-I-859: tasks that can't run take no other task's tries.
//! - GW-I-860: they end when their person is switched off or can no longer edit the files, however that is done; nothing old goes
//!   on once the person is back. GW-I-861: so for a right that an earlier release took away.
//! - GW-I-862: one that reached environments which all went without taking it is given up: it starts no other. GW-I-870: one that
//!   went with a single environment goes again, whatever ended that.
//! - GW-I-871: who takes several of a task's turns takes the oldest first, so two who do never wait for each other.
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::json;
use shared_files::{Change, Result, World, api, creates, lifecycle, passes, world};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{ClientFrame, ConversationId, Event, TurnOrigin};
use uuid::Uuid;

/// Four of the gateway's looks for a watcher's turns.
const LOOKS: Duration = Duration::from_secs(20);

/// A turn under `key` as a start that failed `ago` seconds ago leaves it.
async fn dropped(f: &Fixture, task: &ConversationId, key: &str, ago: i32) -> TestResult {
    let frame = ClientFrame::UserMessage {
        text: "Your watcher w1 printed this. a question".into(),
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: key.starts_with("watcher").then(|| {
            Box::new(TurnOrigin::Watcher {
                watcher: "w1".into(),
            })
        }),
        left_out: None,
    };
    let stored = sqlx::query(
        "INSERT INTO idempotency (key, user_id, route, response_status, response_body, conversation_id, queued_frame, \
         execution_status, execution_error, created_at, updated_at) \
         SELECT $1, c.owner_id, '/api/v1/conversations/' || c.id || '/messages', 202, '{}', c.id, $3, 'failed', 'sandbox_failed', \
         CURRENT_TIMESTAMP - make_interval(secs => $4), CURRENT_TIMESTAMP - make_interval(secs => $4) \
         FROM conversations c WHERE c.id = $2",
    )
    .bind(key)
    .bind(Uuid::parse_str(task.as_str())?)
    .bind(serde_json::to_vec(&frame)?)
    .bind(f64::from(ago))
    .execute(&f.pool)
    .await?;
    assert_eq!(stored.rows_affected(), 1);
    Ok(())
}

fn report(task: &ConversationId) -> String {
    format!("watcher-wake:{task}:7")
}

/// What became of the turn under `key`; none once its row is gone.
async fn state(f: &Fixture, key: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key = $1")
            .bind(key)
            .fetch_optional(&f.pool)
            .await?,
    )
}

async fn until<F: AsyncFn() -> Result<bool>>(what: &str, ready: F) -> TestResult {
    let deadline = tokio::time::Instant::now() + support::liveness_times(3);
    while !ready().await? {
        if tokio::time::Instant::now() > deadline {
            return Err(format!("timed out: {what}").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

// TEST: GW-I-859
/// At most four go in ten seconds, and the longest waiting come first. Four whose decision engine is off were first at every
/// look, were refused, and nobody else's report ever went.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_859_tasks_that_cant_run_take_nobody_elses_tries(pool: PgPool) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (user, _) = f.admin().await?;
        for _ in 0..4 {
            let task = f.conversation(user.id).await?;
            let profile = json!({"name": "p", "display_name": "P", "skills": "all", "mcp_servers": [], "connectors": [],
                "rules": [], "limits": {}, "decision_engine": "gone"});
            sqlx::query("UPDATE conversations SET profile = $2, profile_id = $3, profile_version = 1 WHERE id = $1")
                .bind(Uuid::parse_str(task.id.as_str())?)
                .bind(profile)
                .bind(Uuid::now_v7())
                .execute(&f.pool)
                .await?;
            dropped(f, &task.id, &report(&task.id), 90).await?;
        }
        let healthy = f.conversation(user.id).await?;
        dropped(f, &healthy.id, &report(&healthy.id), 60).await?;
        f.restart().await?;
        until("the healthy task's report goes", async || {
            Ok(f.backend.creates_of(&healthy.id) > 0)
        })
        .await
    })
    .await
}

/// Every turn that goes again by itself, dropped for Lee's task, and a message of Lee's own.
async fn all_dropped(f: &Fixture, w: &World) -> Result<Vec<String>> {
    let task = &w.lees;
    let keys = vec![
        report(task),
        format!("watchers-ended:{task}:s"),
        format!("team-wake:{task}:7"),
        format!("channel-wake:{task}:m:7"),
    ];
    for key in &keys {
        dropped(f, task, key, 60).await?;
    }
    dropped(f, task, "lee's own", 60).await?;
    Ok(keys)
}

/// None of `keys` is left to go by itself: a watcher's is withdrawn, and a wake, whose key the next message's has too, is given
/// up. Lee's own message still says that it wasn't sent.
async fn ended(f: &Fixture, keys: &[String]) -> TestResult {
    let mut left = Vec::new();
    for key in keys {
        let found: (String, Option<String>) = sqlx::query_as(
            "SELECT execution_status, execution_cause FROM idempotency WHERE key = $1",
        )
        .bind(key)
        .fetch_one(&f.pool)
        .await?;
        let wanted = if key.starts_with("watcher") {
            "cancelled"
        } else {
            "failed"
        };
        if found != (wanted.to_owned(), Some("given_up".to_owned())) {
            left.push(format!("{key}: {found:?}"));
        }
    }
    assert!(left.is_empty(), "still there to go: {left:?}");
    assert_eq!(state(f, "lee's own").await?.as_deref(), Some("failed"));
    Ok(())
}

async fn share_goes(pool: PgPool, change: Change) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let keys = all_dropped(f, &w).await?;
        w.take_back(f, change).await?;
        ended(f, &keys).await?;
        w.share_again(f).await?;
        nothing_starts(f).await
    }))
    .await
}

/// Nothing old starts a sandbox, also not after a start of the gateway, which looks at once.
async fn nothing_starts(f: &mut Fixture) -> TestResult {
    let made = creates(f);
    f.restart().await?;
    passes(f).await?;
    tokio::time::sleep(LOOKS / 2).await;
    assert_eq!(creates(f), made, "something old started a sandbox");
    Ok(())
}

// TEST: GW-I-860
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_860_they_end_with_the_share(pool: PgPool) -> TestResult {
    share_goes(pool, Change::Removed).await
}

// TEST: GW-I-860
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_860_they_end_when_it_is_lowered_to_can_view(pool: PgPool) -> TestResult {
    share_goes(pool, Change::View).await
}

// TEST: GW-I-860
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_860_they_end_when_it_is_lowered_by_email(pool: PgPool) -> TestResult {
    share_goes(pool, Change::ViewByEmail).await
}

// TEST: GW-I-860
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_860_they_end_when_their_person_is_switched_off(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let keys = all_dropped(f, &w).await?;
        let (_, admin) = f.admin_once().await?;
        let person = format!("/api/v1/users/{}", w.lee.id);
        for off in [true, false] {
            let change = Some(json!({"disabled": off}));
            let (status, answer) = api(f, &admin, (Method::PATCH, &person), change).await?;
            assert_eq!(status, 200, "{answer}");
            ended(f, &keys).await?;
        }
        nothing_starts(f).await
    }))
    .await
}

// TEST: GW-I-861
/// The right went under a release that left them, and comes back after the upgrade.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_861_a_report_an_earlier_release_left_ends_too(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let keys = [report(&w.lees), format!("watchers-ended:{}:s", w.lees)];
        for key in &keys {
            dropped(f, &w.lees, key, 60).await?;
        }
        dropped(f, &w.lees, "lee's own", 60).await?;
        w.taken_back_by_an_earlier_release(f).await?;
        f.restart().await?;
        until("they end at the first look", async || {
            Ok(state(f, &keys[0]).await?.as_deref() != Some("failed"))
        })
        .await?;
        ended(f, &keys).await?;
        w.share_again(f).await?;
        nothing_starts(f).await
    }))
    .await
}

/// The task's sandbox stops unexpectedly.
async fn lose(f: &Fixture, runtime: Runtime) -> TestResult {
    f.clock.observed().await?;
    let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
    f.backend.lose(&lost).await?;
    drop(runtime);
    Ok(())
}

/// Its next sandbox, after `made` of them.
async fn replaced(f: &Fixture, task: &ConversationId, made: usize) -> Result<Runtime> {
    until("the next sandbox", async || {
        f.clock.advance(Duration::from_secs(1));
        Ok(f.backend.creates.load(Ordering::SeqCst) > made)
    })
    .await?;
    f.forget_runtime(task)?;
    Box::pin(f.runtime_of_sandbox(task)).await
}

/// The report reaches `runtime`, which takes it and says nothing.
async fn reaches(runtime: &mut Runtime) -> TestResult {
    loop {
        if let ClientFrame::UserMessage { text, .. } = runtime.action().await?
            && text.contains("a question")
        {
            return Ok(());
        }
    }
}

// TEST: GW-I-862
/// A runtime that breaks on just this turn cost sandboxes for ever: given up, it read as one whose environment never started, and
/// went again every quarter of an hour.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_862_a_turn_given_up_with_its_sandboxes_starts_no_other(pool: PgPool) -> TestResult {
    let config = "[limits]\nidempotency_hours=1\nidempotency_purge_seconds=1\n";
    support::run_restarting_with(pool, None, config, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        let started = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "tail -f chat.log".into(),
        };
        let woke = Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec!["a question".into()],
            left_out: 0,
            exit: None,
        };
        runtime.send(&lifecycle(1, started)).await?;
        runtime.send(&lifecycle(2, woke)).await?;
        // It goes with each replacement; the fifth loss is the last (GW-I-114, GW-I-574).
        for made in 1..=4 {
            reaches(&mut runtime).await?;
            lose(f, runtime).await?;
            runtime = replaced(f, &task.id, made).await?;
        }
        reaches(&mut runtime).await?;
        lose(f, runtime).await?;
        let key = format!("watcher-wake:{}:2", task.id);
        let all = async || -> Result<Vec<(String, String, Option<String>)>> {
            Ok(sqlx::query_as("SELECT key, execution_status, execution_error FROM idempotency WHERE conversation_id = $1 ORDER BY ordinal")
                .bind(Uuid::parse_str(task.id.as_str())?)
                .fetch_all(&f.pool)
                .await?)
        };
        let given_up = until("it is given up", async || {
            f.clock.advance(Duration::from_secs(1));
            Ok(state(f, &key).await?.as_deref() == Some("failed"))
        })
        .await;
        if let Err(error) = given_up {
            return Err(format!("{error}: {:?}, {} sandboxes", all().await?, creates(f)).into());
        }
        // Nothing else of the task may ask for a sandbox, and the report would be due.
        sqlx::query("UPDATE idempotency SET execution_status = 'cancelled' WHERE conversation_id = $1 AND key <> $2")
            .bind(Uuid::parse_str(task.id.as_str())?)
            .bind(&key)
            .execute(&f.pool)
            .await?;
        sqlx::query("UPDATE idempotency SET updated_at = updated_at - interval '1 hour' WHERE key = $1")
            .bind(&key)
            .execute(&f.pool)
            .await?;
        f.restart().await?;
        let end = tokio::time::Instant::now() + LOOKS / 2;
        while tokio::time::Instant::now() < end {
            assert_eq!(
                state(f, &key).await?.as_deref(),
                Some("failed"),
                "it goes again by itself"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Its page is told which of two goes again: a fresh report does, this one doesn't.
        dropped(f, &task.id, &report(&task.id), 0).await?;
        let path = format!("/api/v1/conversations/{}/messages/queued", task.id);
        let list: serde_json::Value = f.get(&path, &cookie).await?.json().await?;
        let marks: Vec<_> = list["items"]
            .as_array()
            .ok_or("items")?
            .iter()
            .map(|item| (item["state"].as_str(), item["reason"].as_str(), item.get("goes_again")))
            .collect();
        let (state_of, reason) = (Some("dropped"), Some("sandbox_failed"));
        assert_eq!(
            marks,
            [(state_of, reason, None), (state_of, reason, Some(&json!(true)))],
            "{list}"
        );
        // Nobody waits for it any more, so the clean-up takes it in its time.
        sqlx::query("UPDATE idempotency SET created_at = created_at - interval '2 hours' WHERE key = $1")
            .bind(&key)
            .execute(&f.pool)
            .await?;
        until("it is cleaned up", async || Ok(state(f, &key).await?.is_none())).await
    })
    .await
}

// TEST: GW-I-870
/// The gateway stopped while it retired the sandbox that had just been handed the report. The report had no second chance and was
/// gone for good, without a word to its agent.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_870_a_report_lost_with_one_sandbox_goes_again(pool: PgPool) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let started = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "tail -f chat.log".into(),
        };
        let woke = Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec!["a question".into()],
            left_out: 0,
            exit: None,
        };
        runtime.send(&lifecycle(1, started)).await?;
        runtime.send(&lifecycle(2, woke)).await?;
        reaches(&mut runtime).await?;
        let key = format!("watcher-wake:{}:2", task.id);
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        let retiring = sqlx::query(
            "UPDATE sandbox_instances SET phase = 'destroying' WHERE conversation_id = $1",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?;
        assert_eq!(retiring.rows_affected(), 1);
        f.restart().await?;
        until("its end is settled", async || {
            Ok(state(f, &key).await?.as_deref() == Some("failed"))
        })
        .await?;
        // Half a minute later, without waiting for it.
        sqlx::query(
            "UPDATE idempotency SET updated_at = updated_at - interval '31 seconds' WHERE key = $1",
        )
        .bind(&key)
        .execute(&f.pool)
        .await?;
        until("it goes again", async || {
            Ok(state(f, &key).await?.as_deref() != Some("failed"))
        })
        .await
    })
    .await
}

// TEST: GW-I-870
/// The gateway runs on and has long stopped looking for a watcher's turns, as there were none: a start that failed would make it look
/// again, and here none did. The report came just before the task's fifth loss, which is the last, so it was lost with one sandbox.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_870_a_report_lost_with_the_last_sandbox_is_looked_for(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        for made in 1..=4 {
            lose(f, runtime).await?;
            runtime = replaced(f, &task.id, made).await?;
        }
        let started = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "tail -f chat.log".into(),
        };
        let woke = Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec!["a question".into()],
            left_out: 0,
            exit: None,
        };
        runtime.send(&lifecycle(1, started)).await?;
        runtime.send(&lifecycle(2, woke)).await?;
        reaches(&mut runtime).await?;
        // The look at the gateway's start found nothing, and the next one of its own is minutes away.
        tokio::time::sleep(LOOKS / 2).await;
        lose(f, runtime).await?;
        let key = format!("watcher-wake:{}:2", task.id);
        until("it fails with its sandbox", async || {
            f.clock.advance(Duration::from_secs(1));
            Ok(state(f, &key).await?.as_deref() == Some("failed"))
        })
        .await?;
        // Half a minute later, without waiting for it.
        sqlx::query(
            "UPDATE idempotency SET updated_at = updated_at - interval '31 seconds' WHERE key = $1",
        )
        .bind(&key)
        .execute(&f.pool)
        .await?;
        until("it goes again", async || {
            Ok(state(f, &key).await?.as_deref() != Some("failed"))
        })
        .await
    })
    .await
}

/// Whether someone holds the row under `key`.
async fn held(f: &Fixture, key: &str) -> Result<bool> {
    let free: Option<String> =
        sqlx::query_scalar("SELECT key FROM idempotency WHERE key = $1 FOR UPDATE SKIP LOCKED")
            .bind(key)
            .fetch_optional(&f.pool)
            .await?;
    Ok(free.is_none())
}

/// Two reports of one watcher, the older one first. Its row lies behind the newer one's in the table, so who takes them as they
/// come takes the newer one first.
async fn two_reports(f: &Fixture, task: &ConversationId) -> Result<[String; 2]> {
    let keys = [7, 8].map(|seq| format!("watcher-wake:{task}:{seq}"));
    for key in &keys {
        dropped(f, task, key, 60).await?;
    }
    let moved = sqlx::query(
        "WITH gone AS (DELETE FROM idempotency WHERE key = $1 RETURNING *)          INSERT INTO idempotency OVERRIDING SYSTEM VALUE SELECT * FROM gone",
    )
    .bind(&keys[0])
    .execute(&f.pool)
    .await?;
    assert_eq!(moved.rows_affected(), 1);
    Ok(keys)
}

// TEST: GW-I-871
/// The newer report is held by someone else: whoever ends the right waits for it with the older one in hand.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_871_the_end_of_a_right_takes_the_oldest_turn_first(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let keys = two_reports(f, &w.lees).await?;
        let mut other = f.pool.begin().await?;
        sqlx::query("SELECT key FROM idempotency WHERE key = $1 FOR UPDATE")
            .bind(&keys[1])
            .execute(&mut *other)
            .await?;
        let order = async {
            let taken = until("the older one is taken", async || held(f, &keys[0]).await).await;
            other.rollback().await?;
            taken
        };
        let (taken, order) = tokio::join!(w.take_back(f, Change::Removed), order);
        order?;
        taken?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-871
/// So does a watcher's stop, which withdraws what it had reported.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_871_a_watchers_stop_takes_the_oldest_turn_first(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let started = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "tail -f chat.log".into(),
        };
        runtime.send(&lifecycle(1, started)).await?;
        f.until_sequence(&task.id, 1).await?;
        let keys = two_reports(f, &task.id).await?;
        let mut other = f.pool.begin().await?;
        sqlx::query("SELECT key FROM idempotency WHERE key = $1 FOR UPDATE")
            .bind(&keys[1])
            .execute(&mut *other)
            .await?;
        let stopped = Event::WatcherEnded {
            watcher: "w1".into(),
            reason: tqa_types::WatcherEndReason::StoppedByAgent,
            status: None,
        };
        runtime.send(&lifecycle(2, stopped)).await?;
        let taken = until("the older one is taken", async || held(f, &keys[0]).await).await;
        other.rollback().await?;
        taken?;
        until("both are withdrawn", async || {
            Ok(state(f, &keys[0]).await?.as_deref() == Some("cancelled")
                && state(f, &keys[1]).await?.as_deref() == Some("cancelled"))
        })
        .await
    })
    .await
}
