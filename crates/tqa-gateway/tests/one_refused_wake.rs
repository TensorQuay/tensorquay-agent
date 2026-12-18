//! GW-I-470: one agent that can't be woken keeps nobody else asleep. A wake goes as a message does, so it is refused
//! for a full workspace and the like; the others waiting for theirs, in the same channel, in another one and in an
//! agent team, are woken all the same, and the refused one is as soon as it can be.
#[path = "support/agent_team.rs"]
mod agent_team;
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;
use agent_team::{ENABLED, run_ends, send, team, wakes, wakes_reach};
use channel_agent::{Agent, channel, post, text};
use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult};
use tqa_types::ConversationId;

/// Fills the workspace of `task` past its quota, or makes room in it again: its size as the gateway keeps it, and the
/// file itself where a sandbox has the workspace, which the gateway may measure again at any time.
async fn full(f: &Fixture, task: &ConversationId, full: bool) -> TestResult {
    if let Some(directory) = f.backend.mounted(task) {
        let file = directory.join("big.bin");
        if full {
            std::fs::write(file, vec![1_u8; 2 * 1024 * 1024])?;
        } else {
            std::fs::remove_file(file)?;
        }
    }
    let changed = sqlx::query(
        "UPDATE workspaces w SET quota_bytes = 1048576, size_bytes = CASE WHEN $2 THEN 2097152 ELSE 0 END, \
         size_measured_at = CURRENT_TIMESTAMP FROM conversations c WHERE c.workspace_id = w.id AND c.id = $1",
    )
    .bind(uuid::Uuid::parse_str(task.as_str())?)
    .bind(full)
    .execute(&f.pool)
    .await?;
    assert_eq!(changed.rows_affected(), 1, "its workspace");
    Ok(())
}

// TEST: GW-I-470
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_470_a_full_workspace_keeps_no_other_agent_of_its_channel_asleep(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut first = Agent::new(f, owner.id, "Pricing analyst").await?;
        let mut second = Agent::new(f, owner.id, "Data checker").await?;
        let id = channel(
            f,
            &cookie,
            "pricing",
            &[(&first, "member"), (&second, "member")],
        )
        .await?;
        full(f, &first.id, true).await?;
        post(f, &cookie, &id, text("What should we charge?"), None).await?;
        second.woken(f, &id, 0).await?;
        first.quiet(f).await?;
        // Its own wake isn't lost: it comes once there is room again.
        full(f, &first.id, false).await?;
        first.woken(f, &id, 0).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-470
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_470_a_full_workspace_keeps_no_agent_of_another_channel_asleep(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let first = Agent::new(f, owner.id, "Pricing analyst").await?;
        let mut second = Agent::new(f, owner.id, "Data checker").await?;
        // The sweep takes the channels in the order they were made.
        let one = channel(f, &cookie, "pricing", &[(&first, "member")]).await?;
        let other = channel(f, &cookie, "data", &[(&second, "member")]).await?;
        full(f, &first.id, true).await?;
        // Both wakes are the sweep's, as after a restart or a run that was busy.
        f.gateway.channel_wakes_hold(true);
        for id in [&one, &other] {
            post(f, &cookie, id, text("What should we charge?"), None).await?;
        }
        second.quiet(f).await?;
        f.gateway.channel_wakes_hold(false);
        second.woken(f, &other, 0).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-470
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_470_a_leads_full_workspace_keeps_no_helper_asleep(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        // A question for the helpers and a report for the lead, while all of them work: nobody is woken yet.
        for (token, key, body) in [
            (
                &t.lead.1,
                "r-1:c-1",
                json!({"type": "question", "text": "Ready?"}),
            ),
            (
                &t.researcher.1,
                "r-2:c-1",
                json!({"type": "report", "text": "Done."}),
            ),
        ] {
            assert_eq!(send(f, token, key, &body).await?.0, 201);
        }
        full(f, &t.lead.0, true).await?;
        run_ends(f, &t.lead.0, 2, "r-1").await?;
        run_ends(f, &t.reviewer.0, 2, "r-3").await?;
        assert_eq!(
            wakes_reach(f, &t.reviewer.0, 1).await?.len(),
            1,
            "the helper is woken"
        );
        assert!(
            wakes(f, &t.lead.0).await?.is_empty(),
            "its workspace is full"
        );
        full(f, &t.lead.0, false).await?;
        assert_eq!(
            wakes_reach(f, &t.lead.0, 1).await?.len(),
            1,
            "the lead is woken once there is room"
        );
        Ok(())
    })
    .await
}
