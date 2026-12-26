//! The person's Stop watchers (ADR-0042), while the runtime's link is stalled.
//! - GW-I-427: Stop watchers holds no database connection while it waits on the runtime's link (review of #270, round
//!   2, R2-4): a link that takes nothing keeps the stop waiting, and meanwhile none of the gateway's connections sits in
//!   the stop's keyed transaction. When the link goes, the stop is 409 `sandbox_not_ready` and its key isn't taken: the
//!   same stop goes once the runtime is back, and once answered, the same stop again sends nothing.
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::time::Duration;
use support::TestResult;
use tqa_types::{ClientFrame, Event, ServerFrame};

/// How long the stop is watched while it waits on the stalled link.
const WATCHED: Duration = Duration::from_millis(500);

/// The gateway's connections to this test's database inside a transaction that last read the idempotency table, as
/// a keyed request's transaction does while it waits.
async fn keyed_transactions(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid() \
         AND state = 'idle in transaction' AND query LIKE '%FROM idempotency WHERE key=%'",
    )
    .fetch_one(pool)
    .await
}

// TEST: GW-I-427
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_427_stop_watchers_holds_no_connection_while_the_link_is_stalled(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        runtime
            .send(&ServerFrame::Event {
                seq: 1_u64.into(),
                run_id: None,
                step: None,
                ts: time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)?,
                event: Event::WatcherStarted {
                    watcher: "w1".into(),
                    command: "python3 watch_chat.py".into(),
                },
            })
            .await?;
        f.until_sequence(&created.id, 1).await?;
        let sandbox = runtime.sandbox.clone();
        runtime.close().await?;

        // The runtime is linked again, but its link takes nothing, as one that stopped reading.
        let stalled = f
            .gateway
            .stalled_link_for_test(&created.id, sandbox, tqa_types::PROTOCOL_REVISION)
            .await?;
        let stop = format!("/api/v1/conversations/{}/watchers/stop", created.id);
        let request = support::call(
            f,
            reqwest::Method::POST,
            &stop,
            &cookie,
            (Some(serde_json::json!({})), Some("stop-stalled")),
        );
        let watch = async {
            tokio::time::timeout(Duration::from_secs(5), async {
                while stalled.waiting() == 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .map_err(|_| "the stop never reached the link")?;
            // The stop waits on the link now; it must hold no connection in its keyed transaction meanwhile.
            let mut held = 0;
            let until = tokio::time::Instant::now() + WATCHED;
            while tokio::time::Instant::now() < until {
                held = held.max(keyed_transactions(&f.pool).await?);
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let waiting = stalled.waiting();
            drop(stalled);
            Ok::<_, Box<dyn std::error::Error>>((held, waiting))
        };
        let (answer, watched) = tokio::join!(request, watch);
        let (held, waiting) = watched?;
        let (status, refused) = answer?;
        assert_eq!(
            waiting, 1,
            "the stop was still waiting on the link when it was watched"
        );
        assert_eq!(
            held, 0,
            "a connection sat in Stop watchers' keyed transaction while it waited on the link"
        );
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &serde_json::json!("sandbox_not_ready")),
            "{refused}"
        );

        // Its key wasn't taken: the same stop goes once the runtime is back.
        let mut runtime = f.runtime(&created).await?;
        let (status, _) = support::call(
            f,
            reqwest::Method::POST,
            &stop,
            &cookie,
            (Some(serde_json::json!({})), Some("stop-stalled")),
        )
        .await?;
        assert_eq!(status, 202);
        assert!(matches!(
            runtime.action().await?,
            ClientFrame::WatchersStop {}
        ));
        // Answered under that key now: the same stop again is answered again and sends nothing.
        let (status, _) = support::call(
            f,
            reqwest::Method::POST,
            &stop,
            &cookie,
            (Some(serde_json::json!({})), Some("stop-stalled")),
        )
        .await?;
        assert_eq!(status, 202);
        assert!(
            runtime.try_action(Duration::from_secs(1)).await?.is_none(),
            "a stop answered before was sent again"
        );
        Ok(())
    }))
    .await
}
