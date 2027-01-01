//! GW-I-605 (ADR-0042, amended 25 Dec 2026): a watcher runs until it is stopped. No rule of the gateway's own ends its
//! sandbox: not the lifetime, idle or with a run, not a start of the gateway that finds it past the lifetime, not
//! another Desktop that waits for a place. Once its last watcher ended, the lifetime counts from there. The Product
//! Owner's task of 24 Dec 2026: its watcher ended at 06:12, eight hours after its sandbox had started.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult};
use tqa_types::{ConversationId, Event, ServerFrame, WatcherEndReason};
use uuid::Uuid;

/// A one-minute lifetime and a one-day idle window, so only the lifetime acts; a page of the journal is two events.
const CONFIG: &str =
    "[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400\n[limits]\npage_size=2";
const LIFETIME: Duration = Duration::from_mins(1);
/// Long enough for the sandbox's worker to have made several passes.
const QUIET: Duration = Duration::from_secs(1);

fn now_at(seq: u64, event: Event) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        event,
    })
}

fn started(seq: u64, watcher: &str) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    now_at(
        seq,
        Event::WatcherStarted {
            watcher: watcher.into(),
            command: "tail -f chat.log".into(),
        },
    )
}

fn ended(seq: u64, watcher: &str) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    now_at(
        seq,
        Event::WatcherEnded {
            watcher: watcher.into(),
            reason: WatcherEndReason::StoppedByPerson,
            status: None,
        },
    )
}

fn destroyed(f: &Fixture) -> usize {
    f.backend.destroys.load(Ordering::SeqCst)
}

/// Moves the fake clock; the sandbox's worker makes whole passes after it.
async fn advance(f: &Fixture, by: Duration) -> TestResult {
    f.clock.advance(by);
    f.clock.observed().await?;
    f.clock.observed().await?;
    tokio::time::sleep(QUIET).await;
    Ok(())
}

async fn retired(f: &Fixture, when: &str) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while destroyed(f) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| format!("the sandbox still runs {when}").into())
}

/// The turns its sandbox's end made for the task.
async fn told(f: &Fixture, id: &ConversationId) -> Result<i64, Box<dyn std::error::Error>> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watchers-ended:%'",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

async fn post(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &serde_json::json!({"text": text, "attachments": []}),
        )
        .await?;
    assert_eq!(sent.status(), 202, "{}", sent.text().await?);
    Ok(())
}

// TEST: GW-I-605
/// Nine lifetimes later its sandbox is the same, takes a message and runs it, also longer than a busy sandbox's grace; a
/// lifetime after its last watcher's end it goes, and its task is told nothing.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_605_a_sandbox_lives_as_long_as_its_watcher(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1")?).await?;
        f.until_sequence(&task.id, 1).await?;
        f.clock.observed().await?;
        advance(f, LIFETIME * 9).await?;
        assert_eq!(destroyed(f), 0, "ended under its watcher");
        post(f, &cookie, &task.id, "Still there?").await?;
        assert_eq!(
            support::runtime::expected_turn(&mut runtime)
                .await
                .as_deref(),
            Some("Still there?"),
            "past the lifetime it takes no message"
        );
        runtime.send(&support::started(2, "woken")?).await?;
        f.until_sequence(&task.id, 2).await?;
        advance(f, LIFETIME * 9).await?;
        assert_eq!(destroyed(f), 0, "ended under its watcher, with a run");

        // The run stops its watcher, as it does to start another: it isn't cut.
        runtime.send(&ended(3, "w1")?).await?;
        f.until_sequence(&task.id, 3).await?;
        advance(f, LIFETIME / 2).await?;
        assert_eq!(destroyed(f), 0, "cut as its last watcher ended");
        let done = Event::RunCompleted {
            run_id: "woken".parse()?,
        };
        runtime.send(&now_at(4, done)?).await?;
        f.until_sequence(&task.id, 4).await?;
        f.clock.observed().await?;
        f.clock.advance(LIFETIME);
        retired(f, "a lifetime after its last watcher's end").await?;
        tokio::time::sleep(QUIET).await;
        assert_eq!(
            told(f, &task.id).await?,
            0,
            "told of a watcher that had ended"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-605
/// A gateway that starts and finds a watcher's sandbox long past its lifetime leaves it, also when the watcher's start
/// lies many pages back in the journal. One whose watcher had ended a lifetime before goes at the start, as any idle one;
/// one whose watcher had just ended has its lifetime from that end.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_605_a_start_of_the_gateway_leaves_a_watchers_sandbox(pool: PgPool) -> TestResult {
    // Boxed: three tasks and a restart make this future large (clippy::large_futures).
    Box::pin(support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        f.clock.freeze();
        let (watching, stopped, just) = (
            f.conversation(user.id).await?,
            f.conversation(user.id).await?,
            f.conversation(user.id).await?,
        );
        let mut runtime = f.runtime(&watching).await?;
        for (seq, name) in [(1, "w1"), (3, "w2"), (5, "w3"), (7, "w4")] {
            runtime.send(&started(seq, name)?).await?;
            runtime.send(&ended(seq + 1, name)?).await?;
        }
        runtime.send(&started(9, "w5")?).await?;
        f.until_sequence(&watching.id, 9).await?;
        let mut others = Vec::new();
        for task in [&stopped, &just] {
            let mut other = f.runtime(task).await?;
            other.send(&started(1, "w1")?).await?;
            other.send(&ended(2, "w1")?).await?;
            f.until_sequence(&task.id, 2).await?;
            others.push(other);
        }
        drop((runtime, others));
        sqlx::query("UPDATE events SET created_at = created_at - interval '1 hour' WHERE conversation_id = $1")
            .bind(Uuid::parse_str(stopped.id.as_str())?)
            .execute(&f.pool)
            .await?;
        // All are a day old. Only the record's start is moved: its watchers count from `created_at`.
        sqlx::query(
            "UPDATE sandbox_instances SET started_at = CURRENT_TIMESTAMP - interval '1 day'",
        )
        .execute(&f.pool)
        .await?;
        f.restart_keeping_clock().await?;
        let mut runtime = f.runtime(&watching).await?;
        let _just = f.runtime(&just).await?;
        // Its worker may retire this one while its runtime registers: then there is no link.
        let _stopped = f.runtime(&stopped).await;
        retired(f, "though its watcher had ended an hour before").await?;
        tokio::time::sleep(QUIET).await;
        assert_eq!(destroyed(f), 1, "at the start");
        assert!(!f.backend.list_conversations().await?.contains(&stopped.id));
        advance(f, LIFETIME * 9).await?;
        assert_eq!(destroyed(f), 2, "a lifetime after its watcher's end");
        assert!(!f.backend.list_conversations().await?.contains(&just.id));
        assert!(f.backend.list_conversations().await?.contains(&watching.id));
        assert_eq!(told(f, &watching.id).await?, 0);
        post(f, &cookie, &watching.id, "Still there?").await?;
        assert_eq!(
            support::runtime::expected_turn(&mut runtime)
                .await
                .as_deref(),
            Some("Still there?")
        );
        Ok(())
    }))
    .await
}

/// The administrators' list's one row.
async fn listed(
    f: &Fixture,
    cookie: &str,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let path = "/api/v1/admin/sandboxes";
    let (status, body) = support::call(f, Method::GET, path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{body}");
    Ok(body["items"][0].clone())
}

// TEST: GW-I-605
/// The administrators' page says of such a sandbox that a watcher runs and names no time at which it stops; an
/// administrator can still stop it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_605_the_sandboxes_page_names_no_end_for_it(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let before = listed(f, &cookie).await?;
        assert_eq!(before["watching"], false, "{before}");
        assert!(before["stops_at"].is_string(), "{before}");
        runtime.send(&started(1, "w1")?).await?;
        f.until_sequence(&task.id, 1).await?;
        let row = listed(f, &cookie).await?;
        assert_eq!(row["watching"], true, "{row}");
        assert_eq!(row["watchers"], 1, "{row}");
        assert!(row["stops_at"].is_null(), "{row}");
        assert_eq!(row["can_stop"], true, "{row}");
        Ok(())
    })
    .await
}

// TEST: GW-I-857
/// Where watchers wake no task, nobody is told of a Stop and nothing starts them again: the list names none for the
/// question before it, which would promise both, and still says that the sandbox watches.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_857_with_wakes_off_the_list_promises_no_new_start(pool: PgPool) -> TestResult {
    let config = format!("{CONFIG}\n[tasks]\nwatcher_wakes_per_hour=0");
    support::run_configured(pool, None, &config, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1")?).await?;
        f.until_sequence(&task.id, 1).await?;
        let row = listed(f, &cookie).await?;
        assert_eq!(row["watching"], true, "{row}");
        assert!(row["stops_at"].is_null(), "{row}");
        assert_eq!(row["watchers"], 0, "{row}");
        let stop = format!("/api/v1/admin/sandboxes/{}/stop", task.id);
        let body = (Some(serde_json::json!({})), Some("stop"));
        let (status, answer) = support::call(f, Method::POST, &stop, &cookie, body).await?;
        assert!((200..300).contains(&status), "{status} {answer}");
        tokio::time::sleep(QUIET).await;
        assert_eq!(told(f, &task.id).await?, 0, "nobody is told");
        Ok(())
    })
    .await
}
