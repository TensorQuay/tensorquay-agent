//! A channel's and an agent team's wake that waits behind a run (ADR-0014, ADR-0034; decided on 27 Dec 2026). It can: the
//! person's message was handed over, its run hasn't started yet, and a post or a report comes in that moment. What wakes the
//! agent is still unread after that run, so it has to be woken again, whatever ended the run.
//! - GW-I-680: a channel's agent. GW-I-681: a team's lead.
//!
//! After a failure a new wake comes by itself, as its key names the failure (GW-I-346, GW-I-618). After a Stop it didn't:
//! the dropped wake's key was used, so neither the next look nor the next post woke the agent. Each case looks once, with no
//! further post or report.
#[path = "support/agent_team.rs"]
mod agent_team;
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;

use agent_team::{ENABLED, run_ends, send, team, wakes_settle};
use channel_agent::{Agent, WAKE, channel, post, text};
use reqwest::Method;
use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tqa_types::{ClientFrame, ConversationId, ErrorCode, Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How the person's run ends.
#[derive(Clone, Copy, Debug)]
enum End {
    Failed,
    Stopped,
}

impl End {
    fn event(self, run: &str) -> Result<Event> {
        let run_id = run.parse()?;
        Ok(match self {
            Self::Failed => Event::RunFailed {
                run_id,
                code: ErrorCode::Internal,
                reason: "boom".into(),
                provider_message: None,
                too_long: None,
                failure: None,
                provider_code: None,
            },
            Self::Stopped => Event::RunCancelled {
                run_id,
                cause: None,
            },
        })
    }
}

/// The person writes to the task.
async fn says(f: &Fixture, cookie: &str, task: &ConversationId) -> TestResult {
    let path = format!("/api/v1/conversations/{task}/messages");
    let body = json!({"text": "Work on the price list."});
    let (status, answer) = call(
        f,
        Method::POST,
        &path,
        cookie,
        (Some(body), Some("person-1")),
    )
    .await?;
    assert!(status < 300, "{status} {answer}");
    Ok(())
}

/// Waits until a wake of `task` waits behind the turn it was handed.
async fn wake_waits(f: &Fixture, task: &ConversationId) -> TestResult {
    let task = Uuid::parse_str(task.as_str())?;
    tokio::time::timeout(WAKE, async {
        loop {
            let waits: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM idempotency WHERE conversation_id = $1 AND held \
                 AND execution_status = 'queued' AND (key LIKE 'channel-wake:%' OR key LIKE 'team-wake:%'))",
            )
            .bind(task)
            .fetch_one(&f.pool)
            .await?;
            if waits {
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "control: no wake waits behind the person's turn")?
}

async fn a_channels_agent_is_woken_again(pool: PgPool, end: End) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut analyst = Agent::new(f, owner.id, "Pricing analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&analyst, "member")]).await?;
        says(f, &cookie, &analyst.id).await?;
        let Some(ClientFrame::UserMessage {
            channel_wake: None, ..
        }) = analyst.next(f, WAKE).await?
        else {
            return Err("the person's own message".into());
        };
        // Its run hasn't started yet.
        post(f, &cookie, &id, text("@pricing analyst look"), None).await?;
        wake_waits(f, &analyst.id).await?;
        analyst.start(f).await?;
        let run = format!("r-{}", analyst.runs);
        analyst.event(f, end.event(&run)?).await?;
        // One look, and no further post: the wake comes by itself.
        f.gateway.channel_wakes_now().await?;
        analyst
            .woken(f, &id, 0)
            .await
            .map_err(|error| format!("{end:?}: {error}"))?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-680
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_680_a_channels_wake_comes_again_after_a_failed_run(pool: PgPool) -> TestResult {
    a_channels_agent_is_woken_again(pool, End::Failed).await
}

// TEST: GW-I-680
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_680_a_channels_wake_comes_again_after_a_stopped_run(pool: PgPool) -> TestResult {
    a_channels_agent_is_woken_again(pool, End::Stopped).await
}

async fn a_lead_is_woken_again(pool: PgPool, end: End) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let mut t = team(f).await?;
        f.gateway.agent_teams_hold(true);
        run_ends(f, &t.lead.0, 2, "r-1").await?;
        says(f, &t.cookie, &t.lead.0).await?;
        let ClientFrame::UserMessage {
            team_wake: None, ..
        } = t.runtimes[0].action().await?
        else {
            return Err("the person's own message".into());
        };
        // Its run hasn't started yet.
        let report = json!({"type": "report", "text": "The books are kept."});
        let sent = send(f, &t.researcher.1, "r-2:c-1", &report).await?;
        assert_eq!(sent.0, 201, "{}", sent.1);
        wakes_settle(f, &t.lead.0, 1).await?;
        wake_waits(f, &t.lead.0).await?;
        f.gateway
            .events()
            .append(&t.lead.0, support::started(3, "r-5")?)
            .await?;
        let ended = ServerFrame::Event {
            seq: 4.into(),
            run_id: Some("r-5".parse()?),
            step: None,
            ts: "2026-01-01T00:00:00Z".into(),
            event: end.event("r-5")?,
        };
        f.gateway.events().append(&t.lead.0, ended).await?;
        // One look, and no further report: the wake comes by itself.
        f.gateway.reconcile_agent_teams_now().await?;
        match t.runtimes[0].try_action(WAKE).await? {
            Some(ClientFrame::UserMessage {
                team_wake: Some(wake),
                ..
            }) => assert_eq!(wake.after, 0),
            other => return Err(format!("{end:?}: the lead wasn't woken: {other:?}").into()),
        }
        Ok(())
    }))
    .await
}

// TEST: GW-I-681
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_681_a_leads_wake_comes_again_after_a_failed_run(pool: PgPool) -> TestResult {
    a_lead_is_woken_again(pool, End::Failed).await
}

// TEST: GW-I-681
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_681_a_leads_wake_comes_again_after_a_stopped_run(pool: PgPool) -> TestResult {
    a_lead_is_woken_again(pool, End::Stopped).await
}
