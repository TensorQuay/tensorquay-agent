//! GW-I-848: the word that a task's watchers ended with their environment, dropped with a start that failed, is told once another
//! starts. GW-I-849: what a watcher reported and couldn't be said, as no environment started, is never thrown away: the clean-up leaves
//! it, and it is said once, when one starts. It ends with its watcher: stopped by its agent or its person, nothing is said.
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult};
use tqa_sandbox::SandboxBackend;
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame, TurnOrigin, WatcherEndReason};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Ends are told, and nothing idles away meanwhile.
const LIFETIME_CONFIG: &str = "[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
/// Turns are kept an hour, and the clean-up looks every second.
const KEPT_SHORTLY: &str = "[limits]\nidempotency_hours=1\nidempotency_purge_seconds=1\n";

fn journaled(seq: u64, event: Event) -> Result<ServerFrame> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        event,
    })
}

fn started() -> Event {
    Event::WatcherStarted {
        watcher: "w1".into(),
        command: "tail -f chat.log".into(),
    }
}

fn woke() -> Event {
    Event::WatcherWoke {
        watcher: "w1".into(),
        lines: vec!["a question".into()],
        left_out: 0,
        exit: None,
    }
}

/// The states of the task's reports, oldest first.
async fn reports(f: &Fixture, task: &ConversationId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watcher-wake:%' ORDER BY ordinal",
    )
    .bind(Uuid::parse_str(task.as_str())?)
    .fetch_all(&f.pool)
    .await?)
}

async fn until<F: AsyncFn() -> Result<bool>>(what: &str, ready: F) -> TestResult {
    let deadline = tokio::time::Instant::now() + support::liveness();
    while !ready().await? {
        if tokio::time::Instant::now() > deadline {
            return Err(format!("timed out: {what}").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// The task's sandbox stops unexpectedly under its watcher, and the gateway finds it gone.
async fn lose(f: &Fixture, runtime: support::runtime::Runtime) -> TestResult {
    f.clock.observed().await?;
    let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
    f.backend.lose(&lost).await?;
    drop(runtime);
    f.clock.observed().await
}

/// The report as a start that failed leaves it, `hours` after it came.
async fn dropped(f: &Fixture, task: &ConversationId, hours: i32) -> TestResult {
    let changed = sqlx::query(
        "UPDATE idempotency SET execution_status = 'failed', execution_error = 'sandbox_failed', held = false, \
         created_at = CURRENT_TIMESTAMP - make_interval(hours => $2), updated_at = CURRENT_TIMESTAMP \
         WHERE conversation_id = $1 AND key LIKE 'watcher-wake:%'",
    )
    .bind(Uuid::parse_str(task.as_str())?)
    .bind(hours)
    .execute(&f.pool)
    .await?;
    assert_eq!(changed.rows_affected(), 1);
    Ok(())
}

// TEST: GW-I-849
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_849_a_report_outlives_a_days_outage_and_is_said_once(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, KEPT_SHORTLY, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&journaled(1, started())?).await?;
        runtime.send(&journaled(2, woke())?).await?;
        until("the report is a turn", async || Ok(reports(f, &task.id).await?.len() == 1)).await?;
        // Its environment goes, and none starts any more.
        f.backend.fail_create.store(true, Ordering::SeqCst);
        lose(f, runtime).await?;
        until("no environment starts, and what waited is dropped", async || {
            // The gateway tries to replace the lost one a few times, by its own clock.
            f.clock.advance(Duration::from_secs(20));
            Ok(sqlx::query_scalar::<_, bool>(
                "SELECT NOT EXISTS (SELECT 1 FROM sandbox_instances WHERE conversation_id = $1) AND EXISTS (SELECT 1 \
                 FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watchers-ended:%' AND execution_status = 'failed')",
            )
            .bind(Uuid::parse_str(task.id.as_str())?)
            .fetch_one(&f.pool)
            .await?)
        })
        .await?;
        dropped(f, &task.id, 30).await?;
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(reports(f, &task.id).await?, ["failed"], "the clean-up leaves it");
        f.backend.fail_create.store(false, Ordering::SeqCst);
        f.forget_runtime(&task.id)?;
        sqlx::query("UPDATE idempotency SET updated_at = updated_at - interval '31 seconds' WHERE conversation_id = $1")
            .bind(Uuid::parse_str(task.id.as_str())?)
            .execute(&f.pool)
            .await?;
        let before = f.backend.creates_of(&task.id);
        until("an environment starts for it", async || Ok(f.backend.creates_of(&task.id) > before)).await?;
        let mut runtime = f.runtime_for(&task.id).await?;
        let mut said = Vec::new();
        while let Some(ClientFrame::UserMessage { text, .. }) =
            runtime.try_action(Duration::from_secs(3)).await?
        {
            said.push(text);
        }
        assert_eq!(
            said.iter().filter(|text| text.contains("a question")).count(),
            1,
            "once: {said:?}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-849
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_849_a_stopped_watchers_report_is_taken_back(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&journaled(1, started())?).await?;
        runtime.send(&journaled(2, woke())?).await?;
        until("the report is a turn", async || {
            Ok(reports(f, &task.id).await? == ["delivered"])
        })
        .await?;
        dropped(f, &task.id, 0).await?;
        let ended = Event::WatcherEnded {
            watcher: "w1".into(),
            reason: WatcherEndReason::StoppedByAgent,
            status: None,
        };
        runtime.send(&journaled(3, ended)?).await?;
        until("it is withdrawn", async || {
            Ok(reports(f, &task.id).await? == ["cancelled"])
        })
        .await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-848
/// The word that a task's watchers ended with their environment is told once. When the next environment couldn't start, it went
/// with that start: the watcher was gone, and nobody ever said so.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_848_the_end_of_the_watchers_is_told_once_an_environment_starts_again(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&journaled(1, started())?).await?;
        f.until_sequence(&task.id, 1).await?;
        f.backend
            .fail_create
            .store(true, Ordering::SeqCst);
        lose(f, runtime).await?;
        // The turn is made, its environment doesn't start, and it is dropped.
        let statuses = async || -> Result<Vec<String>> {
            Ok(sqlx::query_scalar(
                "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watchers-ended:%'",
            )
            .bind(Uuid::parse_str(task.id.as_str())?)
            .fetch_all(&f.pool)
            .await?)
        };
        let deadline = tokio::time::Instant::now() + support::liveness();
        while statuses().await? != ["failed"] {
            if tokio::time::Instant::now() > deadline {
                return Err(format!("never dropped: {:?}", statuses().await?).into());
            }
            // The gateway tries to replace a lost one a few times, by its own clock; then the turn starts one anew.
            f.clock.advance(Duration::from_secs(20));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        f.backend
            .fail_create
            .store(false, Ordering::SeqCst);
        // By itself, half a minute after the start that failed.
        sqlx::query(
            "UPDATE idempotency SET updated_at = updated_at - interval '31 seconds' WHERE conversation_id = $1",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?;
        f.forget_runtime(&task.id)?;
        let created = f.backend.creates_of(&task.id);
        let deadline = tokio::time::Instant::now() + support::liveness();
        while f.backend.creates_of(&task.id) == created {
            if tokio::time::Instant::now() > deadline {
                return Err(format!("nothing starts for it: {:?}", statuses().await?).into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let mut runtime = f.runtime_for(&task.id).await?;
        let (text, origin) = loop {
            if let ClientFrame::UserMessage { text, origin, .. } = runtime.action().await? {
                break (text, origin.map(|origin| *origin));
            }
        };
        assert_eq!(origin, Some(TurnOrigin::Watcher { watcher: "w1".into() }), "{text}");
        assert!(text.contains("tail -f chat.log"), "{text}");
        assert_eq!(statuses().await?.len(), 1, "told once");
        Ok(())
    })
    .await
}
