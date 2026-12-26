//! GW-I-074 (ADR-0021 amendment): when the per-sandbox network pool is exhausted, accepted work waits in the queue
//! instead of failing, the episode is counted, and the work starts once a subnet is free again. GW-I-480: until then it
//! is tried about once a second, however much waits, and not at every turn of the admission.
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use sqlx::PgPool;
use std::sync::atomic::Ordering;
use support::{Fixture, TestResult, run};

async fn metrics(f: &Fixture) -> Result<String, Box<dyn std::error::Error>> {
    use tower::ServiceExt;
    let response = f
        .gateway
        .metrics_router()
        .oneshot(axum::http::Request::get("/metrics").body(axum::body::Body::empty())?)
        .await?;
    Ok(String::from_utf8(
        http_body_util::BodyExt::collect(response.into_body())
            .await?
            .to_bytes()
            .to_vec(),
    )?)
}

// TEST: GW-I-074
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_074_an_exhausted_network_pool_queues_work_until_a_subnet_is_free(
    pool: PgPool,
) -> TestResult {
    run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        f.backend.pool_exhausted.store(true, Ordering::SeqCst);
        let conversation = f.conversation(owner.id).await?;
        let path = format!("/api/v1/conversations/{}/messages", conversation.id);
        let accepted = f
            .action(&path, &cookie, Some("pool-full"), &json!({"text":"start"}))
            .await?;
        assert_eq!(accepted.status(), 202);
        // The create finds no subnet: its admission record and token reservation are released and admission tries
        // again (every pass re-admits and releases it, so the store is sampled only for the failure that must not
        // happen), and nothing fails.
        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        let failed: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM idempotency WHERE key='pool-full' AND execution_status='failed'",
        )
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(failed, 0);
        let status: String =
            sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key='pool-full'")
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(status, "queued", "the work waits instead of failing");
        assert!(
            metrics(f)
                .await?
                .contains("tqa_sandbox_network_pool_exhausted_total"),
            "the episode is counted"
        );
        // A subnet is free again: the next admission pass starts the sandbox and the work runs.
        f.backend.pool_exhausted.store(false, Ordering::SeqCst);
        f.gateway.sandboxes().admission_pass_now().await?;
        // The pass's worker makes the sandbox: wait for it, then connect its runtime with that sandbox's own token. The
        // fixture's `runtime` asked for a sandbox itself (`ensure`) beside the worker's, and on a loaded runner the
        // second registration was refused `sandbox_token_exists` (main's CI on 3388b41a9, 23 Nov 2026).
        // The token authenticates only once the gateway has bound it to the sandbox (runtime_tokens' sandbox_id), which
        // happens after the backend's create returns: connecting when the fake backend has the token but the binding is
        // not stored yet answered 401 on a loaded runner (PR #168's CI, 23 Nov 2026). Wait for both.
        let id = uuid::Uuid::parse_str(&conversation.id.to_string())?;
        tokio::time::timeout(support::liveness(), async {
            loop {
                let bound: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM runtime_tokens WHERE conversation_id = $1 AND sandbox_id IS NOT NULL",
                )
                .bind(id)
                .fetch_one(&f.pool)
                .await
                .unwrap_or(0);
                if bound > 0 && matches!(f.backend.live_token(&conversation.id).await, Ok(Some(_))) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await?;
        let _runtime = f.runtime_of_sandbox(&conversation.id).await?;
        assert!(
            f.backend.created(&conversation.id).is_some(),
            "a sandbox exists"
        );
        Ok(())
    })
    .await
}

/// Sends a message to a new task of `owner`'s, which then waits for its sandbox.
async fn waits(
    f: &Fixture,
    (owner, cookie): (uuid::Uuid, &str),
    key: &str,
) -> Result<tqa_types::ConversationId, Box<dyn std::error::Error>> {
    let task = f.conversation(owner).await?.id;
    let path = format!("/api/v1/conversations/{task}/messages");
    let accepted = f
        .action(&path, cookie, Some(key), &json!({"text": key}))
        .await?;
    assert_eq!(accepted.status(), 202);
    Ok(task)
}

/// Waits until each of `tasks` has a sandbox.
async fn all_start(f: &Fixture, tasks: &[tqa_types::ConversationId]) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while tasks.iter().any(|id| f.backend.created(id).is_none()) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "the work never started once a subnet was free")?;
    Ok(())
}

// TEST: GW-I-480
/// Each try writes the record, a token's reservation and a log line, and deletes the first two again. Waiting costs the
/// work nothing: it starts soon after a subnet is free.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_480_work_that_finds_no_subnet_is_tried_again_about_once_a_second(
    pool: PgPool,
) -> TestResult {
    run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        f.backend.pool_exhausted.store(true, Ordering::SeqCst);
        let task = waits(f, (owner.id, &cookie), "no-subnet").await?;
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let tries = f.backend.creates.load(Ordering::SeqCst);
        assert!((2..=5).contains(&tries), "{tries} tries in 3 seconds");
        f.backend.pool_exhausted.store(false, Ordering::SeqCst);
        all_start(f, &[task]).await
    })
    .await
}

// TEST: GW-I-480
/// The pause is the pool's, not each task's. With a subnet free again nobody waits for a turn of their own.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_480_four_tasks_without_a_subnet_are_tried_no_more_often_than_one(
    pool: PgPool,
) -> TestResult {
    run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        f.backend.pool_exhausted.store(true, Ordering::SeqCst);
        let mut tasks = Vec::new();
        for key in ["a", "b", "c", "d"] {
            tasks.push(waits(f, (owner.id, &cookie), key).await?);
        }
        // Each message may find a place itself as it comes: counted from here on.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let before = f.backend.creates.load(Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let tries = f.backend.creates.load(Ordering::SeqCst) - before;
        assert!((2..=5).contains(&tries), "{tries} tries in 3 seconds");
        f.backend.pool_exhausted.store(false, Ordering::SeqCst);
        all_start(f, &tasks).await
    })
    .await
}
