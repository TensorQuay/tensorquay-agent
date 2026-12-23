//! GW-I-588: a sandbox that runs, but whose runtime has had no link for two minutes while work waits, counts as lost and is
//! replaced (found on 22 Dec 2026: it kept its place until its idle time or, with a message waiting, until its lifetime's
//! end). A runtime that can dial has dialled many times by then (RT-I-095); this is for one that can't: hung, or gone while
//! its container runs on.
#[path = "support/held_desktop.rs"]
mod held_desktop;
#[path = "support/fixture.rs"]
mod support;

use std::{sync::atomic::Ordering, time::Duration};

use sqlx::PgPool;
use support::{Fixture, TestResult};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{ConversationId, Event, ServerFrame};
use uuid::Uuid;

const TEXT: &str = "Are you there?";
/// How long a link may be away with work waiting, and how far apart two passes may be to count as watching all the while.
const AWAY: Duration = Duration::from_mins(2);
const STEP: Duration = Duration::from_secs(5);

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The task's worker has seen its runtime's link and works: it looks for one now and then, and a link gone between two looks
/// leaves it waiting for the sandbox's start. Only a worker past that start reads the clock.
async fn until_at_work(f: &Fixture) -> TestResult {
    f.clock.observed().await
}

/// A task whose container runs on and whose link is down, the clock standing still.
async fn cut(f: &Fixture) -> Result<(String, ConversationId)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let runtime = f.runtime(&task).await?;
    until_at_work(f).await?;
    drop(runtime);
    f.until_unlinked(&task.id).await?;
    f.clock.freeze();
    a_pass(f).await?;
    Ok((cookie, task.id))
}

async fn says(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &serde_json::json!({"text": TEXT, "attachments": []}),
        )
        .await?;
    assert_eq!(sent.status(), 202);
    a_pass(f).await
}

/// A whole pass of the worker over what is true now: the first question may have been asked before, and the second one's
/// answer has been acted on once the third comes. A sandbox replaced meanwhile is asked for no more, which is as good.
async fn a_pass(f: &Fixture) -> TestResult {
    let asked = || -> Result<usize> {
        let asked = f.backend.address_asked.lock().map_err(|_| "lock")?;
        Ok(asked.values().sum())
    };
    let (before, made) = (asked()?, f.backend.creates.load(Ordering::SeqCst));
    tokio::time::timeout(support::liveness(), async {
        while asked()? < before + 3 && f.backend.creates.load(Ordering::SeqCst) == made {
            f.clock.changes();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await?
}

/// `time` passes under the worker's eyes.
async fn passes(f: &Fixture, time: Duration) -> TestResult {
    let (mut left, sandboxes) = (time, made(f));
    // Once the sandbox is replaced its worker waits for the new runtime, and no more passes come.
    while !left.is_zero() && made(f) == sandboxes {
        let step = left.min(STEP);
        f.clock.advance(step);
        a_pass(f).await?;
        left = left.saturating_sub(step);
    }
    Ok(())
}

fn made(f: &Fixture) -> usize {
    f.backend.creates.load(Ordering::SeqCst)
}

// TEST: GW-I-588
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_588_a_sandbox_without_a_link_for_two_minutes_is_replaced_for_what_waits(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = cut(f).await?;
        says(f, &cookie, &id).await?;
        passes(f, AWAY.saturating_sub(STEP * 2)).await?;
        assert_eq!(made(f), 1, "it still has time");
        let old = f.backend.list().await?.pop().ok_or("no sandbox")?;
        passes(f, STEP * 4).await?;
        tokio::time::timeout(support::liveness(), async {
            while made(f) < 2 {
                f.clock.changes();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| "the message waits for a link that never comes")?;
        f.forget_runtime(&id)?;
        let mut next = Box::pin(f.runtime_of_sandbox(&id)).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut next).await.as_deref(),
            Some(TEXT)
        );
        assert!(
            !f.backend.list().await?.contains(&old),
            "the old one is gone"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-588
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_588_with_nothing_waiting_it_stays_until_its_idle_time(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        cut(f).await?;
        passes(f, AWAY * 2).await?;
        assert_eq!(made(f), 1);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        Ok(())
    })
    .await
}

// TEST: GW-I-588
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_588_a_link_that_came_back_starts_the_two_minutes_anew(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = cut(f).await?;
        says(f, &cookie, &id).await?;
        passes(f, Duration::from_secs(100)).await?;
        let mut runtime = f.runtime_for(&id).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut runtime)
                .await
                .as_deref(),
            Some(TEXT)
        );
        a_pass(f).await?;
        drop(runtime);
        f.until_unlinked(&id).await?;
        says(f, &cookie, &id).await?;
        passes(f, Duration::from_secs(100)).await?;
        assert_eq!(made(f), 1, "the same sandbox all along");
        Ok(())
    })
    .await
}

// TEST: GW-I-588
/// Time in which the gateway itself couldn't look (its database was away, the machine slept) says nothing about the
/// sandbox, whose runtime couldn't link either: it isn't counted.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_588_time_the_gateway_didnt_watch_isnt_counted(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = cut(f).await?;
        says(f, &cookie, &id).await?;
        passes(f, STEP * 2).await?;
        f.clock.advance(AWAY * 2);
        a_pass(f).await?;
        passes(f, STEP * 2).await?;
        assert_eq!(made(f), 1);
        Ok(())
    })
    .await
}

/// As [`cut`], with a run open in the sandbox.
async fn cut_at_work(f: &Fixture) -> Result<(String, ConversationId)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&task).await?;
    let run_id = "run-1".parse()?;
    runtime
        .send(&ServerFrame::Event {
            seq: 1.into(),
            run_id: None,
            step: None,
            ts: "2026-12-24T02:00:00Z".into(),
            event: Event::RunStarted { run_id },
        })
        .await?;
    f.until_sequence(&task.id, 1).await?;
    until_at_work(f).await?;
    drop(runtime);
    f.until_unlinked(&task.id).await?;
    f.clock.freeze();
    a_pass(f).await?;
    Ok((cookie, task.id))
}

async fn history(f: &Fixture, id: &ConversationId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT frame->'event'->>'type' FROM events WHERE conversation_id = $1 ORDER BY seq",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_all(&f.pool)
    .await?)
}

// TEST: GW-I-588
/// The run may go on inside the sandbox: a message that waits behind it doesn't end it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_588_a_sandbox_at_work_is_left_to_its_run(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = cut_at_work(f).await?;
        says(f, &cookie, &id).await?;
        passes(f, AWAY * 2).await?;
        assert_eq!(made(f), 1);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        assert_eq!(history(f, &id).await?, ["run.started"]);
        Ok(())
    })
    .await
}

// TEST: GW-I-589
/// Unless its person stopped it, which no link takes: the gateway ends the run itself, once, and what was written after
/// the Stop is the next sandbox's first turn.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_589_a_stop_no_link_takes_ends_the_run_within_two_minutes(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = cut_at_work(f).await?;
        let stopped = f
            .action(
                &format!("/api/v1/conversations/{id}/runs/run-1/cancel"),
                &cookie,
                Some(&Uuid::now_v7().to_string()),
                &serde_json::json!({}),
            )
            .await?;
        assert_eq!(stopped.status(), 202);
        says(f, &cookie, &id).await?;
        passes(f, AWAY.saturating_sub(STEP * 2)).await?;
        assert_eq!(
            history(f, &id).await?,
            ["run.started"],
            "a link may still take it"
        );
        passes(f, STEP * 4).await?;
        tokio::time::timeout(support::liveness(), async {
            while history(f, &id).await?.len() < 2 || made(f) < 2 {
                f.clock.changes();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await
        .map_err(|_| "the stopped run goes on, or what was written after it waits")??;
        assert_eq!(history(f, &id).await?, ["run.started", "run.cancelled"]);
        f.forget_runtime(&id)?;
        let mut next = Box::pin(f.runtime_of_sandbox(&id)).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut next).await.as_deref(),
            Some(TEXT)
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-588
/// A Desktop whose screen a person holds stays until they hand it back, whatever waits and however long (GW-I-503).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_588_a_desktop_held_by_a_person_stays_until_the_hand_back(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        held_desktop::desktop(f, &task.id).await?;
        let runtime = f.runtime(&task).await?;
        until_at_work(f).await?;
        let (page, bridge) = held_desktop::taken_over(f, &task.id, &cookie).await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        f.clock.freeze();
        a_pass(f).await?;
        says(f, &cookie, &task.id).await?;
        passes(f, AWAY * 2).await?;
        assert_eq!(made(f), 1);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        drop((page, bridge));
        tokio::time::timeout(support::liveness_times(4), async {
            while made(f) < 2 {
                f.clock.changes();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| "handed back, and the message still waits for a link")?;
        Ok(())
    })
    .await
}

// TEST: GW-I-588
/// A sandbox that is only starting has never had a link. However long the two minutes are over, they aren't asked for: no
/// pass comes before its runtime has registered, and the start has a bound of its own (`[sandbox] ready_seconds`).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_588_a_sandbox_that_is_starting_is_given_its_time(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        f.clock.freeze();
        let sent = f
            .action(
                &format!("/api/v1/conversations/{id}/messages"),
                &cookie,
                Some(&Uuid::now_v7().to_string()),
                &serde_json::json!({"text": TEXT, "attachments": []}),
            )
            .await?;
        assert_eq!(sent.status(), 202);
        tokio::time::timeout(support::liveness(), async {
            while f.backend.list().await?.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await??;
        // Twenty looks of a pass's length, had there been passes.
        for _ in 0..20 {
            f.clock.advance(STEP * 3);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(made(f), 1);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        let mut runtime = Box::pin(f.runtime_of_sandbox(&id)).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut runtime)
                .await
                .as_deref(),
            Some(TEXT)
        );
        assert_eq!(made(f), 1);
        Ok(())
    })
    .await
}
