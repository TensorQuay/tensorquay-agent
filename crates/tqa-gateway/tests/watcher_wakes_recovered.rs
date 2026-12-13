//! Watchers wake their task (ADR-0042): a wake the gateway stored but never made a turn of (it stopped, or its store
//! answered too late, between the two) becomes one when the task's runtime registers again (review of #270, round 2).
//! - GW-I-426: a stored wake with no turn becomes the task's next turn at the runtime's next registration, once; the
//!   lines of a watcher stopped after them, and a wake from before the sandbox, are left alone, while a watcher's exit
//!   still says it ended.
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, Event, ServerFrame, TurnOrigin, WatcherEndReason, WatcherExit};
use uuid::Uuid;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);

/// A journal frame at `seq`, timed now (in the sandbox), or long before it with `old`.
fn at(seq: u64, event: Event, old: bool) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    let ts = if old {
        "2026-01-01T00:00:00Z".to_owned()
    } else {
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?
    };
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts,
        event,
    })
}

fn woke(watcher: &str, lines: &[&str], exit: Option<WatcherExit>) -> Event {
    Event::WatcherWoke {
        watcher: watcher.into(),
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        left_out: 0,
        exit,
    }
}

async fn count_turns(
    f: &Fixture,
    conversation: &tqa_types::ConversationId,
) -> Result<i64, Box<dyn std::error::Error>> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watcher-wake:%'",
    )
    .bind(Uuid::parse_str(conversation.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

/// Closes the runtime's link and waits until the gateway has seen it go.
async fn gone(
    f: &Fixture,
    conversation: &tqa_types::ConversationId,
    mut runtime: support::runtime::Runtime,
) -> TestResult {
    runtime.close().await?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.gateway.readiness().is_ready(conversation).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}

// TEST: GW-I-426
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_426_a_stored_wake_with_no_turn_becomes_one_when_the_runtime_is_back(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let runtime = f.runtime(&created).await?;
        // Stored as the link stores it, but its turn never made: the gateway went between the two. Stored once the
        // link is gone, so this registration's own check can't make the turn first.
        gone(f, &created.id, runtime).await?;
        f.gateway
            .events()
            .append(
                &created.id,
                at(1, woke("w1", &["Alice: is my order shipped?"], None), false)?,
            )
            .await?;
        tokio::time::sleep(QUIET).await;
        assert_eq!(
            count_turns(f, &created.id).await?,
            0,
            "the wake has no turn yet"
        );

        let mut runtime = f.runtime(&created).await?;
        let action = tokio::time::timeout(Duration::from_secs(5), runtime.action())
            .await
            .map_err(|_| "the stored wake never became a turn")??;
        let ClientFrame::UserMessage { text, origin, .. } = action else {
            return Err("expected the wake as a user turn".into());
        };
        assert_eq!(
            origin.as_deref(),
            Some(&TurnOrigin::Watcher {
                watcher: "w1".into()
            })
        );
        assert!(text.contains("Alice: is my order shipped?"), "{text}");
        assert_eq!(count_turns(f, &created.id).await?, 1);

        // Registering again sends it no second time.
        gone(f, &created.id, runtime).await?;
        let mut runtime = f.runtime(&created).await?;
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "one turn a wake"
        );
        assert_eq!(count_turns(f, &created.id).await?, 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-426
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_426_a_stopped_watcher_s_lines_and_an_earlier_sandbox_s_wake_stay_unsaid(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let runtime = f.runtime(&created).await?;
        gone(f, &created.id, runtime).await?;
        let events = f.gateway.events();
        // w0's wake is from before this sandbox; w1 printed, then the agent stopped it; w2 exited by itself.
        events
            .append(
                &created.id,
                at(1, woke("w0", &["from an earlier sandbox"], None), true)?,
            )
            .await?;
        events
            .append(
                &created.id,
                at(2, woke("w1", &["a line nobody waits for now"], None), false)?,
            )
            .await?;
        let stopped = Event::WatcherEnded {
            watcher: "w1".into(),
            reason: WatcherEndReason::StoppedByAgent,
            status: None,
        };
        events.append(&created.id, at(3, stopped, false)?).await?;
        let exit = WatcherExit {
            status: "exit status: 2".into(),
            last: vec!["no such file".into()],
        };
        events
            .append(&created.id, at(4, woke("w2", &[], Some(exit)), false)?)
            .await?;
        let exited = Event::WatcherEnded {
            watcher: "w2".into(),
            reason: WatcherEndReason::Exited,
            status: Some("exit status: 2".into()),
        };
        events.append(&created.id, at(5, exited, false)?).await?;

        let mut runtime = f.runtime(&created).await?;
        let action = tokio::time::timeout(Duration::from_secs(5), runtime.action())
            .await
            .map_err(|_| "the exited watcher's wake never became a turn")??;
        let ClientFrame::UserMessage { text, origin, .. } = action else {
            return Err("expected the exit as a user turn".into());
        };
        assert_eq!(
            origin.as_deref(),
            Some(&TurnOrigin::Watcher {
                watcher: "w2".into()
            })
        );
        assert!(text.contains("exit status: 2"), "{text}");
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "w0's and w1's wakes stay unsaid"
        );
        assert_eq!(count_turns(f, &created.id).await?, 1);
        Ok(())
    })
    .await
}
