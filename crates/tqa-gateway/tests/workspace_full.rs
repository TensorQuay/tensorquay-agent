//! GW-I-473: a full Docker workspace is no dead end. Its person's message goes through, so the agent can make room; a
//! run that starts above the limit may grow by 64 MiB and is stopped past that, as any run is past the limit. Turns
//! that no person sent are refused meanwhile, and a channel's comes once there is room. The files are sparse: they are
//! charged their full length, and cost the test nothing.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::{Agent, WAKE, channel, post, text};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use support::{Fixture, TestResult, call, liveness};
use tqa_types::{ClientFrame, ConversationId, ErrorCode, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MIB: u64 = 1 << 20;
/// A quota of 1 MiB; its margin's floor puts the limit at 257 MiB. A run is measured every 5 s.
const SMALL: &str = "[workspaces]\nquota_bytes=1048576\ncheck_seconds=5\n";
/// Longer than any wait between two measurements.
const MEASURED: Duration = Duration::from_secs(20);

/// `cookie`'s message to the task: the status and the answer.
async fn message(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    words: &str,
) -> Result<(u16, Value)> {
    let path = format!("/api/v1/conversations/{id}/messages");
    let key = Uuid::now_v7().to_string();
    let body = Some(json!({"text": words}));
    call(f, Method::POST, &path, cookie, (body, Some(&key))).await
}

/// The agent gets its person's message and starts its run, `before` done in its workspace first.
async fn starts(
    f: &Fixture,
    agent: &mut Agent,
    before: impl FnOnce(PathBuf) -> TestResult,
) -> TestResult {
    match agent.next(f, WAKE).await? {
        Some(ClientFrame::UserMessage {
            channel_wake: None, ..
        }) => {}
        other => return Err(format!("not the person's message: {other:?}").into()),
    }
    before(f.backend.mounted(&agent.id).ok_or("mounted")?)?;
    agent.start(f).await
}

/// `photos.bin` in the workspace is `bytes` long.
fn photos(bytes: u64) -> impl FnOnce(PathBuf) -> TestResult {
    move |workspace| Ok(std::fs::File::create(workspace.join("photos.bin"))?.set_len(bytes)?)
}

fn grow(f: &Fixture, agent: &Agent, bytes: u64) -> TestResult {
    photos(bytes)(f.backend.mounted(&agent.id).ok_or("mounted")?)
}

/// The next `run.cancel` the agent's run gets within `wait`.
async fn cancelled(f: &Fixture, agent: &mut Agent, wait: Duration) -> Result<bool> {
    let started = Instant::now();
    while let Some(left) = wait.checked_sub(started.elapsed()) {
        match agent.next(f, left).await? {
            Some(ClientFrame::RunCancel { .. }) => return Ok(true),
            Some(_) => {}
            None => return Ok(false),
        }
    }
    Ok(false)
}

/// Waits until the run's workspace is measured again at `bytes` or more; a run stopped meanwhile is an error.
async fn goes_on_at(f: &Fixture, agent: &mut Agent, bytes: u64) -> TestResult {
    let since: time::OffsetDateTime = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&f.pool)
        .await?;
    let started = Instant::now();
    loop {
        if cancelled(f, agent, Duration::from_millis(100)).await? {
            return Err(format!("stopped at {bytes} bytes").into());
        }
        // Until the first measurement both are NULL.
        let measured: bool = sqlx::query_scalar(
            "SELECT COALESCE(w.size_bytes >= $2 AND w.size_measured_at > $3, FALSE) FROM workspaces w \
             JOIN conversations c ON c.workspace_id = w.id WHERE c.id = $1",
        )
        .bind(agent.uuid)
        .bind(i64::try_from(bytes)?)
        .bind(since)
        .fetch_one(&f.pool)
        .await?;
        if measured {
            return Ok(());
        }
        assert!(
            started.elapsed() < MEASURED,
            "never measured at {bytes} bytes"
        );
    }
}

/// Waits until the workspace's recorded size is within its quota again.
async fn has_room(f: &Fixture, agent: &Agent) -> TestResult {
    let started = Instant::now();
    loop {
        let size: Option<i64> = sqlx::query_scalar(
            "SELECT w.size_bytes FROM workspaces w JOIN conversations c ON c.workspace_id = w.id WHERE c.id = $1",
        )
        .bind(agent.uuid)
        .fetch_one(&f.pool)
        .await?;
        if size.is_some_and(|size| size < 1 << 20) {
            return Ok(());
        }
        assert!(started.elapsed() < MEASURED, "still recorded as {size:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The size the gateway recorded for the task's workspace.
async fn recorded(f: &Fixture, id: &ConversationId, bytes: u64) -> TestResult {
    sqlx::query(
        "UPDATE workspaces w SET size_bytes = $2, size_measured_at = CURRENT_TIMESTAMP FROM conversations c \
         WHERE c.workspace_id = w.id AND c.id = $1",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .bind(i64::try_from(bytes)?)
    .execute(&f.pool)
    .await?;
    Ok(())
}

/// The agent's first run left 300 MiB and was stopped for it, above the limit.
async fn filled(f: &Fixture, cookie: &str, agent: &mut Agent) -> TestResult {
    let (status, answer) = message(f, cookie, &agent.id, "Collect the photos.").await?;
    assert_eq!(status, 202, "{answer}");
    starts(f, agent, photos(300 * MIB)).await?;
    assert!(
        cancelled(f, agent, MEASURED).await?,
        "the first run is stopped"
    );
    agent.end(f).await
}

// TEST: GW-I-473
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_473_the_agent_of_a_full_workspace_can_make_room(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, SMALL, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agent = Agent::new(f, owner.id, "Photos").await?;
        filled(f, &cookie, &mut agent).await?;

        let (status, answer) = message(f, &cookie, &agent.id, "Delete last year's.").await?;
        assert_eq!(status, 202, "{answer}");
        starts(f, &mut agent, |_| Ok(())).await?;
        goes_on_at(f, &mut agent, 300 * MIB).await?;
        let workspace = f.backend.mounted(&agent.id).ok_or("mounted")?;
        std::fs::remove_file(workspace.join("photos.bin"))?;
        agent.end(f).await?;
        has_room(f, &agent).await?;

        let (status, answer) = message(f, &cookie, &agent.id, "Now sort the rest.").await?;
        assert_eq!(status, 202, "{answer}");
        starts(f, &mut agent, |_| Ok(())).await
    }))
    .await
}

// TEST: GW-I-473
/// The run may write what it needs to look and to sort, not go on collecting. The next one starts from where it ended.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_473_a_run_that_starts_full_is_stopped_once_it_grows(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, SMALL, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agent = Agent::new(f, owner.id, "Photos").await?;
        filled(f, &cookie, &mut agent).await?;

        let (status, answer) = message(f, &cookie, &agent.id, "Collect more.").await?;
        assert_eq!(status, 202, "{answer}");
        let mut stream = f.stream(&agent.id, &cookie, agent.seq).await?;
        starts(f, &mut agent, |_| Ok(())).await?;
        goes_on_at(f, &mut agent, 300 * MIB).await?;
        grow(f, &agent, 340 * MIB)?;
        goes_on_at(f, &mut agent, 340 * MIB).await?;
        grow(f, &agent, 400 * MIB)?;
        assert!(
            cancelled(f, &mut agent, MEASURED).await?,
            "100 MiB more than it started with"
        );
        // The person is told, not retryable: the first notice, that it is over, may come before.
        tokio::time::timeout(liveness(), async {
            loop {
                if let ServerFrame::Error {
                    code: ErrorCode::WorkspaceQuota,
                    retryable: false,
                    ..
                } = stream.next().await?.1
                {
                    return Ok::<(), Box<dyn std::error::Error>>(());
                }
            }
        })
        .await
        .map_err(|_| "the stop was never told")??;
        agent.end(f).await?;

        let (status, answer) = message(f, &cookie, &agent.id, "Then delete some.").await?;
        assert_eq!(status, 202, "{answer}");
        starts(f, &mut agent, |_| Ok(())).await?;
        goes_on_at(f, &mut agent, 400 * MIB).await
    }))
    .await
}

// TEST: GW-I-473
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_473_while_a_run_is_going_a_message_and_send_now_go_too(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, SMALL, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agent = Agent::new(f, owner.id, "Photos").await?;
        let (status, answer) = message(f, &cookie, &agent.id, "Collect the photos.").await?;
        assert_eq!(status, 202, "{answer}");
        // Over the quota, within its margin: the run goes on.
        starts(f, &mut agent, photos(2 * MIB)).await?;
        goes_on_at(f, &mut agent, 2 * MIB).await?;

        let (status, answer) = message(f, &cookie, &agent.id, "Delete last year's first.").await?;
        assert_eq!((status, &answer["held"]), (202, &json!(true)), "{answer}");
        let path = format!(
            "/api/v1/conversations/{}/runs/r-{}/send-now",
            agent.id, agent.runs
        );
        let now = (Some(json!({})), Some("now"));
        let (status, answer) = call(f, Method::POST, &path, &cookie, now).await?;
        assert_eq!(status, 202, "{answer}");
        assert!(
            cancelled(f, &mut agent, WAKE).await?,
            "Send now stops the run"
        );
        agent.end(f).await?;
        match agent.next(f, WAKE).await? {
            Some(ClientFrame::UserMessage { text, .. }) => {
                assert_eq!(text, "Delete last year's first.");
                Ok(())
            }
            other => Err(format!("the waiting message didn't go: {other:?}").into()),
        }
    }))
    .await
}

// TEST: GW-I-473
/// A control, green before the fix too: nobody is there to say what may be deleted, so these don't go.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_473_a_turn_no_person_sent_is_refused_while_it_is_full(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, SMALL, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut photos = Agent::new(f, owner.id, "Photos").await?;
        let mut sales = Agent::new(f, owner.id, "Sales").await?;
        recorded(f, &photos.id, 300 * MIB).await?;

        // Another task's message: refused to the task that sent it.
        let (status, answer) =
            message(f, &cookie, &sales.id, "Ask Photos for the new ones.").await?;
        assert_eq!(status, 202, "{answer}");
        starts(f, &mut sales, |_| Ok(())).await?;
        let sent = f
            .client
            .post(f.url(&format!("/runtime/tasks/{}/messages", photos.id)))
            .bearer_auth(sales.token(f)?)
            .header("idempotency-key", "r-1:c-1")
            .json(&json!({"text": "Any new photos?", "attachments": []}))
            .send()
            .await?;
        assert_eq!(sent.status(), 409);
        assert_eq!(
            sent.json::<Value>().await?["error"]["code"],
            "workspace_quota"
        );

        // A channel's wake: not while it's full, and once there is room.
        let shop = channel(f, &cookie, "shop", &[(&photos, "member")]).await?;
        post(f, &cookie, &shop, text("New photos are in."), None).await?;
        photos.quiet(f).await?;
        recorded(f, &photos.id, 0).await?;
        photos.woken(f, &shop, 0).await?;
        Ok(())
    }))
    .await
}

/// `owner` shares the workspace of `task` with `user`.
async fn share(
    f: &Fixture,
    (cookie, workspace): (&str, &str),
    user: Uuid,
    access: &str,
) -> TestResult {
    let path = format!("/api/v1/workspaces/{workspace}/shares/{user}");
    let body = Some(json!({"access": access}));
    let (status, answer) = call(f, Method::PUT, &path, cookie, (body, None)).await?;
    assert!((200..300).contains(&status), "{status} {answer}");
    Ok(())
}

// TEST: GW-I-473
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_473_whoever_may_change_a_shared_one_can_make_room(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, SMALL, async |f| {
        let (kim, cookie) = f.admin().await?;
        let (lee, lees_cookie) = f.member("lee@example.invalid").await?;
        let (sam, sams_cookie) = f.member("sam@example.invalid").await?;
        let kims = Agent::new(f, kim.id, "Photos").await?;
        let workspace: Uuid =
            sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1")
                .bind(kims.uuid)
                .fetch_one(&f.pool)
                .await?;
        let workspace = workspace.to_string();
        share(f, (&cookie, &workspace), lee.id, "write").await?;
        share(f, (&cookie, &workspace), sam.id, "read").await?;
        let task = |key: &'static str| {
            let body = json!({"title": "Tidy", "model_route": "local", "workspace_id": workspace});
            (Some(body), Some(key))
        };
        let path = "/api/v1/conversations";
        let (status, made) = call(f, Method::POST, path, &lees_cookie, task("lees")).await?;
        assert_eq!(status, 201, "{made}");
        // Who may only look has no task there, full or not.
        let (status, refused) = call(f, Method::POST, path, &sams_cookie, task("sams")).await?;
        assert_eq!(status, 403, "{refused}");
        recorded(f, &kims.id, 300 * MIB).await?;

        let id: ConversationId = made["id"].as_str().ok_or("id")?.parse()?;
        let uuid = Uuid::parse_str(id.as_str())?;
        let mut lees = Agent {
            id,
            uuid,
            runtime: None,
            seq: 0,
            runs: 0,
        };
        let (status, answer) = message(f, &lees_cookie, &lees.id, "Delete last year's.").await?;
        assert_eq!(status, 202, "{answer}");
        starts(f, &mut lees, photos(300 * MIB)).await?;
        goes_on_at(f, &mut lees, 300 * MIB).await?;
        grow(f, &lees, 0)?;
        lees.end(f).await?;
        has_room(f, &kims).await
    }))
    .await
}

// TEST: GW-I-473
/// A control, green before the fix too: a run that starts within the limit, however near, has the limit as its line.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_473_a_run_that_starts_within_the_limit_is_stopped_at_the_limit(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, SMALL, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agent = Agent::new(f, owner.id, "Photos").await?;
        let (status, answer) = message(f, &cookie, &agent.id, "Collect the photos.").await?;
        assert_eq!(status, 202, "{answer}");
        starts(f, &mut agent, photos(250 * MIB)).await?;
        goes_on_at(f, &mut agent, 250 * MIB).await?;
        // Less than 64 MiB more than it started with, but past the limit.
        grow(f, &agent, 300 * MIB)?;
        assert!(
            cancelled(f, &mut agent, MEASURED).await?,
            "stopped at the limit"
        );
        Ok(())
    }))
    .await
}
