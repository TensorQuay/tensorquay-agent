//! GW-I-576: a sandbox that runs while its runtime isn't linked (its network was cut, 23 Dec 2026). What waits for it is
//! left alone until the link is back, and the log says so once; a message written into a link that had already gone
//! silent goes out again once the runtime has registered anew, and only then.
#[path = "support/log_capture.rs"]
mod log_capture;
#[path = "support/fixture.rs"]
mod support;

use std::{collections::BTreeMap, time::Duration};

use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult, runtime::Runtime, workspace_link as link};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame, WorkspaceOp};
use uuid::Uuid;

/// `[limits] io_timeout`, short: the log speaks after one of them, a message is taken back after three.
const SHORT_IO: Duration = Duration::from_secs(1);
const WAITS: &str = "its runtime isn't linked";
const SNAPSHOT: &str = "delivering without it";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn capture_logs() -> Result<log_capture::Capture> {
    static CAPTURE: std::sync::OnceLock<Option<log_capture::Capture>> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = log_capture::Capture::default();
            let filter = tqa_gateway::logging::filter(None).ok()?;
            let subscriber = tracing_subscriber::fmt()
                .with_writer(capture.clone())
                .with_ansi(false)
                .with_env_filter(filter)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .ok()
                .map(|()| capture)
        })
        .clone()
        .ok_or_else(|| "another global tracing subscriber was already set".into())
}

/// How many of the task's log lines say `words`.
fn said(logs: &log_capture::Capture, id: &ConversationId, words: &str) -> Result<usize> {
    Ok(logs
        .text()?
        .lines()
        .filter(|line| line.contains(id.as_str()) && line.contains(words))
        .count())
}

/// Tasks in microVMs, whose workspace only the runtime can read.
fn microvm() -> String {
    format!(
        "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n[limits]\nio_timeout={}\n",
        "b".repeat(64),
        SHORT_IO.as_secs()
    )
}

async fn says(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &json!({"text": text, "attachments": []}),
        )
        .await?;
    assert_eq!(sent.status(), 202);
    Ok(())
}

async fn state(f: &Fixture, id: &ConversationId) -> Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND route LIKE '%/messages'",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

/// The runtime's next turn, its workspace read for the snapshot on the way: the message, and how often it was read.
async fn turn(runtime: &mut Runtime) -> Result<(ClientFrame, usize)> {
    let mut read = 0;
    for _ in 0..16 {
        match runtime.action().await? {
            ClientFrame::WorkspaceRequest { request_id, op } => {
                read += usize::from(matches!(op, WorkspaceOp::Manifest { .. }));
                link::answer(runtime, request_id, &op, &BTreeMap::new()).await?;
            }
            message @ ClientFrame::UserMessage { .. } => return Ok((message, read)),
            ClientFrame::WorkspaceCancel { .. } => {}
            other => return Err(format!("unexpected action {other:?}").into()),
        }
    }
    Err("the message never arrived".into())
}

fn text(frame: &ClientFrame) -> &str {
    match frame {
        ClientFrame::UserMessage { text, .. } => text,
        _ => "",
    }
}

// TEST: GW-I-576
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_576_a_message_waits_untouched_until_the_runtime_is_linked_again(
    pool: PgPool,
) -> TestResult {
    let logs = capture_logs()?;
    support::run_configured(pool, None, &microvm(), async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let runtime = f.runtime(&task).await?;
        // Its worker has seen the link: only one past the sandbox's start reads the clock.
        f.clock.observed().await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        says(f, &cookie, &task.id, "Are you there?").await?;
        // Many passes of 250 ms, well past the time after which the log speaks.
        let end = tokio::time::Instant::now() + SHORT_IO * 4;
        while tokio::time::Instant::now() < end {
            assert_eq!(
                state(f, &task.id).await?,
                "queued",
                "never claimed without a link"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(said(&logs, &task.id, WAITS)?, 1, "said once");
        assert_eq!(said(&logs, &task.id, SNAPSHOT)?, 0, "no snapshot tried");
        // Linked again: the workspace is read once, for this message, which goes out once.
        let mut runtime = f.runtime_for(&task.id).await?;
        let (message, read) = turn(&mut runtime).await?;
        assert_eq!((text(&message), read), ("Are you there?", 1));
        assert!(
            runtime.try_action(SHORT_IO * 2).await?.is_none(),
            "and nothing more"
        );
        assert_eq!(state(f, &task.id).await?, "delivered");
        assert_eq!(said(&logs, &task.id, WAITS)?, 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-576
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_576_each_absence_is_said_and_a_quick_redial_is_not(pool: PgPool) -> TestResult {
    let logs = capture_logs()?;
    support::run_configured(pool, None, &microvm(), async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut run = 0;
        let mut runtime = f.runtime(&task).await?;
        // Away for less than the bound, then twice for longer; something waits each time.
        for (away, lines) in [(SHORT_IO / 4, 0), (SHORT_IO * 2, 1), (SHORT_IO * 2, 2)] {
            drop(runtime);
            f.until_unlinked(&task.id).await?;
            run += 1;
            let sent = format!("Message {run}");
            says(f, &cookie, &task.id, &sent).await?;
            tokio::time::sleep(away).await;
            assert_eq!(said(&logs, &task.id, WAITS)?, lines);
            runtime = f.runtime_for(&task.id).await?;
            let (message, _) = turn(&mut runtime).await?;
            assert_eq!(text(&message), sent);
            runtime.answer(f, &task.id, message).await?;
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-576
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_576_a_message_written_into_a_silent_link_goes_out_again_after_the_redial(
    pool: PgPool,
) -> TestResult {
    let config = format!("[limits]\nio_timeout={}\n", SHORT_IO.as_secs());
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        // Kept open and never read from here on: to the gateway it looks linked, as over a cut network.
        let silent = f.runtime(&task).await?;
        says(f, &cookie, &task.id, "Into the silence").await?;
        tokio::time::timeout(support::liveness(), async {
            while state(f, &task.id).await? != "delivered" {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        })
        .await??;
        // The runtime gives the silent link up and dials anew.
        let mut runtime = f.runtime_for(&task.id).await?;
        let began = tokio::time::Instant::now();
        let (message, _) = turn(&mut runtime).await?;
        assert_eq!(text(&message), "Into the silence");
        assert!(
            began.elapsed() >= SHORT_IO * 2,
            "only once it is clear that no run took it"
        );
        // Taken now: its run is in the journal, and it never goes out a third time.
        runtime
            .send(&ServerFrame::Event {
                seq: 1.into(),
                run_id: None,
                step: None,
                ts: "2026-12-23T12:00:00Z".into(),
                event: Event::RunStarted {
                    run_id: "run-1".parse()?,
                },
            })
            .await?;
        f.until_sequence(&task.id, 1).await?;
        assert!(runtime.try_action(SHORT_IO * 5).await?.is_none());
        drop(silent);
        Ok(())
    })
    .await
}

// TEST: GW-I-576
/// An ordinary redial takes seconds and is no news, however many passes find the link away meanwhile. Here the log would
/// speak after 10 s, and the runtime is back after 2.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_576_a_redial_within_the_bound_is_not_logged(pool: PgPool) -> TestResult {
    let logs = capture_logs()?;
    let config = "[limits]\nio_timeout=10\n";
    support::run_configured(pool, None, config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let runtime = f.runtime(&task).await?;
        f.clock.observed().await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        says(f, &cookie, &task.id, "Are you there?").await?;
        tokio::time::sleep(SHORT_IO * 2).await;
        let mut runtime = f.runtime_for(&task.id).await?;
        let (message, _) = turn(&mut runtime).await?;
        assert_eq!(text(&message), "Are you there?");
        assert_eq!(said(&logs, &task.id, WAITS)?, 0);
        Ok(())
    })
    .await
}
