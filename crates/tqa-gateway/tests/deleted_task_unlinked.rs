//! GW-I-577: a deleted task's sandbox goes with it, also when its runtime never hears of the delete. Until 18.6.1 the
//! delete only closed the runtime's link and left the rest to the runtime: it dials again, is refused and ends. One
//! whose connection had died unnoticed (its network was cut, 23 Dec 2026) ran on. With a message waiting, every pass
//! ended at the hand-over, before the idle time was looked at, so the sandbox kept its place until its lifetime's end.
//! The runtimes here are dropped, and the engine's containers run on: nobody is left to hear anything.

#[path = "support/fixture.rs"]
mod support;

use std::{sync::atomic::Ordering, time::Duration};

use reqwest::Method;
use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tqa_sandbox::SandboxBackend;
use tqa_types::ConversationId;
use uuid::Uuid;

/// One place, so another task runs only once the deleted one has given it back.
const ONE_PLACE: &str = "[sandbox]\nmax_live=1";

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

/// The task's link goes once its worker has seen it: only a worker past the sandbox's start reads the clock.
async fn cut(f: &Fixture, task: &tqa_gateway::Conversation) -> TestResult {
    let runtime = f.runtime(task).await?;
    f.clock.observed().await?;
    drop(runtime);
    f.until_unlinked(&task.id).await
}

async fn delete(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    let path = format!("/api/v1/conversations/{id}");
    assert_eq!(
        call(f, Method::DELETE, &path, cookie, (None, None))
            .await?
            .0,
        204
    );
    Ok(())
}

/// Waits for the engine to hold no sandbox. The clock stands still, so no idle time and no lifetime can end one.
async fn until_none_is_left(f: &Fixture) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while !f.backend.list().await?.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| "the deleted task's sandbox still runs")??;
    Ok(())
}

// TEST: GW-I-577
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_577_a_deleted_task_whose_message_waits_for_a_dead_link_gives_its_place_back(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ONE_PLACE, async |f| {
        let (owner, cookie) = f.admin().await?;
        let deleted = f.conversation(owner.id).await?;
        let next = f.conversation(owner.id).await?;
        cut(f, &deleted).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        says(f, &cookie, &deleted.id, "Are you there?").await?;
        delete(f, &cookie, &deleted.id).await?;
        until_none_is_left(f).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1, "removed once");
        // Its place is free: the next task's sandbox starts, and its message goes out.
        says(f, &cookie, &next.id, "My turn.").await?;
        let mut runtime = f.runtime_for(&next.id).await?;
        assert!(matches!(
            runtime.action().await?,
            tqa_types::ClientFrame::UserMessage { ref text, .. } if text == "My turn."
        ));
        Ok(())
    })
    .await
}

// TEST: GW-I-577
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_577_a_deleted_task_with_nothing_waiting_doesnt_keep_its_sandbox_for_the_idle_time(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ONE_PLACE, async |f| {
        let (owner, cookie) = f.admin().await?;
        let deleted = f.conversation(owner.id).await?;
        cut(f, &deleted).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        delete(f, &cookie, &deleted.id).await?;
        until_none_is_left(f).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1, "removed once");
        Ok(())
    })
    .await
}

// TEST: GW-I-577
/// The other side: a task that wasn't deleted keeps its sandbox while its link is away, and its message.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_577_a_task_that_wasnt_deleted_keeps_its_sandbox_without_a_link(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ONE_PLACE, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        cut(f, &task).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        says(f, &cookie, &task.id, "Are you there?").await?;
        // A dozen passes of 250 ms.
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(f.backend.list().await?.len(), 1, "the same sandbox runs on");
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        let mut runtime = f.runtime_for(&task.id).await?;
        assert!(matches!(
            runtime.action().await?,
            tqa_types::ClientFrame::UserMessage { ref text, .. } if text == "Are you there?"
        ));
        Ok(())
    })
    .await
}
