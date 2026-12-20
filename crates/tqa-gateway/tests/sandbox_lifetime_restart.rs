//! GW-I-520 to GW-I-522, GW-I-525 to GW-I-527 (ARCHITECTURE §4.4, reaper rule 1): a sandbox's lifetime counts from its
//! own start, also across restarts of the gateway. It counted from the new gateway's start, so a sandbox outlived its
//! limit by any number of restarts. Every restart keeps the fixture's frozen clock; a sandbox's start is moved into the
//! past in its record, as the database's clock isn't the test's. The lifetime is an hour and the margins are minutes,
//! so a slow computer's seconds change nothing.

#[path = "support/fixture.rs"]
mod support;
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult};
use tqa_sandbox::SandboxBackend;
use tqa_types::ConversationId;
use uuid::Uuid;

/// A one-hour lifetime and a one-day idle window, so only the lifetime acts.
const CONFIG: &str = "[sandbox]\nmax_lifetime_seconds=3600\nidle_seconds=86400";
/// The gateway's grace for a busy sandbox at its lifetime (`manager::idle::LIFETIME_GRACE`).
const GRACE: Duration = Duration::from_mins(2);

const fn minutes(count: u64) -> Duration {
    Duration::from_mins(count)
}

/// The sandbox's record says that it started `ago` minutes before now (after now when negative).
async fn started_ago(f: &Fixture, id: &ConversationId, ago: i32) -> TestResult {
    let changed = sqlx::query(
        "UPDATE sandbox_instances SET started_at = CURRENT_TIMESTAMP - make_interval(mins => $2) \
         WHERE conversation_id = $1",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .bind(ago)
    .execute(&f.pool)
    .await?
    .rows_affected();
    assert_eq!(changed, 1, "the sandbox's record");
    Ok(())
}

/// Waits until the sandbox's worker has made one whole pass (it reads the clock in each).
async fn passes(f: &Fixture) -> TestResult {
    f.clock.observed().await?;
    f.clock.observed().await
}

async fn advance(f: &Fixture, by: Duration) -> TestResult {
    f.clock.advance(by);
    passes(f).await
}

fn destroyed(f: &Fixture) -> usize {
    f.backend.destroys.load(Ordering::SeqCst)
}

/// Waits for the retirement itself: a retired sandbox's worker stops reading the clock.
async fn retired(f: &Fixture, when: &str) -> TestResult {
    tokio::time::timeout(Duration::from_secs(10), async {
        while destroyed(f) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| format!("the sandbox still runs {when}").into())
}

// TEST: GW-I-525
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_525_several_short_gateway_lives_add_up_to_one_lifetime(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        passes(f).await?;
        for age in [25, 50] {
            advance(f, minutes(25)).await?;
            assert_eq!(destroyed(f), 0, "retired {age} minutes after its start");
            started_ago(f, &task.id, age).await?;
            drop(runtime);
            f.restart_keeping_clock().await?;
            runtime = f.runtime(&task).await?;
            passes(f).await?;
        }
        advance(f, minutes(5)).await?;
        assert_eq!(destroyed(f), 0, "retired 55 minutes after its start");
        f.clock.advance(minutes(5));
        retired(f, "an hour after its start, in the gateway's third life").await
    })
    .await
}

// TEST: GW-I-520
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_520_an_idle_sandbox_past_its_lifetime_goes_at_the_start(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        started_ago(f, &task.id, 120).await?;
        assert_eq!(destroyed(f), 0, "retired before the restart");
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = f.runtime(&task).await?;
        retired(f, "after a start that found it two hours old").await?;
        f.until_released(&task.id).await?;
        // The task goes on: its next message gets a new sandbox.
        let sent = f
            .action(
                &format!("/api/v1/conversations/{}/messages", task.id),
                &cookie,
                Some(&Uuid::now_v7().to_string()),
                &serde_json::json!({"text": "Go on.", "attachments": []}),
            )
            .await?;
        assert_eq!(sent.status(), 202, "{}", sent.text().await?);
        tokio::time::timeout(support::DEADLINE, async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-521
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_521_a_sandbox_within_its_lifetime_goes_at_its_own_time(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        started_ago(f, &task.id, 40).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = f.runtime(&task).await?;
        passes(f).await?;
        advance(f, minutes(15)).await?;
        assert_eq!(destroyed(f), 0, "retired 55 minutes after its start");
        f.clock.advance(minutes(5));
        retired(f, "an hour after its start, 20 minutes after the restart").await
    })
    .await
}

// TEST: GW-I-522
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_522_a_busy_sandbox_past_its_lifetime_gets_the_whole_grace_from_the_start(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&support::started(1, "long")?).await?;
        f.until_sequence(&task.id, 1).await?;
        passes(f).await?;
        started_ago(f, &task.id, 120).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = f.runtime(&task).await?;
        passes(f).await?;
        advance(f, GRACE.saturating_sub(Duration::from_secs(1))).await?;
        assert_eq!(destroyed(f), 0, "a busy sandbox gets the whole grace");
        // Within the grace it takes no new work: the message waits for its replacement.
        let sent = f
            .action(
                &format!("/api/v1/conversations/{}/messages", task.id),
                &cookie,
                Some(&Uuid::now_v7().to_string()),
                &serde_json::json!({"text": "And then?", "attachments": []}),
            )
            .await?;
        assert_eq!(sent.status(), 202, "{}", sent.text().await?);
        passes(f).await?;
        let waits: String = sqlx::query_scalar(
            "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND route LIKE '%/messages'",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(waits, "queued", "new work reached a sandbox past its lifetime");
        f.clock.advance(Duration::from_secs(1));
        retired(f, "past the grace").await?;
        tokio::time::timeout(support::DEADLINE, async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        // The replacement is handed the run's journal to resume from.
        f.forget_runtime(&task.id)?;
        let replacement = f.runtime_of_sandbox(&task.id).await?;
        assert_eq!(replacement.config["last_stored_seq"], 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-526
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_526_a_replacement_s_lifetime_counts_from_the_replacement(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&support::started(1, "long")?).await?;
        f.until_sequence(&task.id, 1).await?;
        passes(f).await?;
        started_ago(f, &task.id, 40).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.forget_runtime(&task.id)?;
        f.clock.advance(Duration::from_secs(1));
        tokio::time::timeout(support::DEADLINE, async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        let replacement = f.runtime_of_sandbox(&task.id).await?;
        passes(f).await?;
        let minutes_old: f64 = sqlx::query_scalar(
            "SELECT (EXTRACT(EPOCH FROM CURRENT_TIMESTAMP - started_at) / 60)::float8 \
             FROM sandbox_instances WHERE conversation_id = $1",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert!(
            minutes_old < 10.0,
            "the replacement's record says it started {minutes_old:.0} minutes ago"
        );
        drop(replacement);
        Ok(())
    })
    .await
}

// TEST: GW-I-527
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_527_a_start_in_the_future_counts_as_now(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        // The database's clock was set back since the sandbox started.
        started_ago(f, &task.id, -30).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = f.runtime(&task).await?;
        passes(f).await?;
        advance(f, minutes(55)).await?;
        assert_eq!(destroyed(f), 0, "retired before a lifetime had passed");
        f.clock.advance(minutes(5));
        retired(f, "a lifetime after the restart").await
    })
    .await
}
