//! GW-I-572: one sandbox without its network never keeps the gateway from starting (found on 22 Dec 2026: every start
//! ended with "sandbox has no internal network address", so nobody could sign in). SBX-C-027 is the engine's half.
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::sync::atomic::Ordering;
use support::{Fixture, TestResult, run_restarting};
use tqa_sandbox::SandboxBackend;
use tqa_types::{Event, ServerFrame};

fn started() -> Result<ServerFrame, Box<dyn std::error::Error>> {
    Ok(ServerFrame::Event {
        seq: 1.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event: Event::RunStarted {
            run_id: "open".parse()?,
        },
    })
}

/// A task whose run is open in its live sandbox; its runtime's link is closed again.
async fn working(
    f: &Fixture,
    owner: uuid::Uuid,
) -> Result<tqa_gateway::Conversation, Box<dyn std::error::Error>> {
    let task = f.conversation(owner).await?;
    f.runtime(&task).await?.send(&started()?).await?;
    f.until_sequence(&task.id, 1).await?;
    Ok(task)
}

// TEST: GW-I-572
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_572_a_sandbox_without_its_network_is_replaced_at_the_start(
    pool: PgPool,
) -> TestResult {
    run_restarting(pool, async |f| {
        let (user, _) = f.admin().await?;
        let (cut, other) = (working(f, user.id).await?, working(f, user.id).await?);
        let sandboxes = f.backend.list().await?;
        let of = |task: &tqa_gateway::Conversation| {
            sandboxes
                .iter()
                .find(|handle| handle.conversation_id == task.id)
                .cloned()
                .ok_or("the task has no sandbox")
        };
        let (lost, kept) = (of(&cut)?, of(&other)?);
        f.backend
            .without_address
            .lock()
            .map_err(|_| "lock")?
            .insert(lost.id.clone());

        f.restart().await?;

        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < 3 {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        let live = f.backend.list().await?;
        assert!(!live.contains(&lost), "the lost sandbox is removed");
        assert!(
            live.contains(&kept),
            "the other task's sandbox is untouched"
        );
        assert_eq!(live.len(), 2, "one sandbox for each task");
        // The open run goes on in the new sandbox, from what was stored.
        f.forget_runtime(&cut.id)?;
        let runtime = f.runtime(&cut).await?;
        assert_ne!(runtime.sandbox.as_str(), lost.id);
        assert_eq!(runtime.config["last_stored_seq"], 1);
        let runtime = f.runtime(&other).await?;
        assert_eq!(runtime.sandbox.as_str(), kept.id);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-572
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_572_an_engine_that_gives_no_answer_still_ends_the_start(pool: PgPool) -> TestResult {
    run_restarting(pool, async |f| {
        let (user, _) = f.admin().await?;
        working(f, user.id).await?;
        let before = f.backend.list().await?;
        f.gateway.cancel();
        f.backend.address_timeout.store(true, Ordering::SeqCst);
        let started = f.start_again().await;
        assert!(
            matches!(
                started,
                Err(tqa_gateway::GatewayError::Sandbox {
                    stage: "inventory",
                    ..
                })
            ),
            "{started:?}"
        );
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        assert_eq!(f.backend.list().await?, before);
        f.backend.address_timeout.store(false, Ordering::SeqCst);
        Ok(())
    })
    .await
}
