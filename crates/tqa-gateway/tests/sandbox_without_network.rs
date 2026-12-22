//! GW-I-572: one sandbox without its network never keeps the gateway from starting (found on 22 Dec 2026: every start
//! ended with "sandbox has no internal network address", so nobody could sign in). SBX-C-027 and SBX-F-047 are the engine's half.
//! GW-I-575: under a running gateway a sandbox off its network has two minutes to come back before it counts as lost.
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, run_restarting, runtime::Runtime};
use tqa_sandbox::{SandboxBackend, SandboxHandle};
use tqa_types::{Event, ServerFrame};

fn frame(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

async fn sandbox_of(
    f: &Fixture,
    task: &tqa_gateway::Conversation,
) -> Result<SandboxHandle, Box<dyn std::error::Error>> {
    let live = f.backend.list().await?;
    let found = live.into_iter().find(|s| s.conversation_id == task.id);
    Ok(found.ok_or("the task has no sandbox")?)
}

/// The sandbox runs on, off its network, as SBX-C-027 and SBX-F-047 report one.
fn take_address(f: &Fixture, sandbox: &SandboxHandle) -> TestResult {
    let mut without = f.backend.without_address.lock().map_err(|_| "lock")?;
    without.insert(sandbox.id.clone());
    Ok(())
}

/// Its network has it again, at the same address.
fn give_address_back(f: &Fixture, sandbox: &SandboxHandle) -> TestResult {
    let mut without = f.backend.without_address.lock().map_err(|_| "lock")?;
    without.remove(&sandbox.id);
    Ok(())
}

/// A whole pass of the sandbox's worker over what is true now: the first question may have been asked before, the second
/// one's answer has been acted on once the third comes.
async fn a_pass(f: &Fixture, sandbox: &SandboxHandle) -> TestResult {
    let asked = || -> Result<usize, Box<dyn std::error::Error>> {
        let asked = f.backend.address_asked.lock().map_err(|_| "lock")?;
        Ok(asked.get(&sandbox.id).copied().unwrap_or_default())
    };
    let before = asked()?;
    tokio::time::timeout(support::liveness(), async {
        while asked()? < before + 3 {
            f.clock.changes();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await?
}

async fn until_creates(f: &Fixture, count: usize) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while f.backend.creates.load(Ordering::SeqCst) < count {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    Ok(())
}

/// A task whose run is open in its live sandbox, with its runtime still linked: a worker that hasn't seen its sandbox
/// ready yet waits for that, and looks for a lost one only afterwards.
async fn working(
    f: &Fixture,
    owner: uuid::Uuid,
) -> Result<(tqa_gateway::Conversation, Runtime), Box<dyn std::error::Error>> {
    let task = f.conversation(owner).await?;
    let mut runtime = f.runtime(&task).await?;
    let started = Event::RunStarted {
        run_id: "open".parse()?,
    };
    runtime.send(&frame(1, started)).await?;
    f.until_sequence(&task.id, 1).await?;
    Ok((task, runtime))
}

// TEST: GW-I-572
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_572_a_sandbox_without_its_network_is_replaced_at_the_start(
    pool: PgPool,
) -> TestResult {
    run_restarting(pool, async |f| {
        let (user, _) = f.admin().await?;
        let (cut, cut_link) = working(f, user.id).await?;
        let (other, other_link) = working(f, user.id).await?;
        let (lost, kept) = (sandbox_of(f, &cut).await?, sandbox_of(f, &other).await?);
        take_address(f, &lost)?;

        drop((cut_link, other_link));
        f.restart().await?;

        until_creates(f, 3).await?;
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

// TEST: GW-I-575
// Cut off for a moment, again and again: the sandbox, its processes and its open run stay (GW-I-318 on the real stack).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_575_a_sandbox_back_on_its_network_in_time_lives_on(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, _) = f.admin().await?;
        let (cut, mut link) = working(f, user.id).await?;
        let sandbox = sandbox_of(f, &cut).await?;
        f.clock.freeze();
        // Together past the two minutes: each cut has its own.
        for _ in 0..3 {
            take_address(f, &sandbox)?;
            a_pass(f, &sandbox).await?;
            f.clock.advance(Duration::from_secs(119));
            a_pass(f, &sandbox).await?;
            give_address_back(f, &sandbox)?;
            a_pass(f, &sandbox).await?;
            f.clock.advance(Duration::from_secs(5));
        }
        assert_eq!(f.backend.creates.load(Ordering::SeqCst), 1);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        assert_eq!(f.backend.list().await?, [sandbox]);
        // Its runtime, never cut from its place, ends its run.
        let ended = Event::RunCompleted {
            run_id: "open".parse()?,
        };
        link.send(&frame(2, ended)).await?;
        f.until_sequence(&cut.id, 2).await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-575
// A deleted task's sandbox goes at once, on its network or off it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_575_a_deleted_tasks_sandbox_isnt_waited_for(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, cookie) = f.admin().await?;
        let (cut, _link) = working(f, user.id).await?;
        let sandbox = sandbox_of(f, &cut).await?;
        f.clock.freeze();
        take_address(f, &sandbox)?;
        a_pass(f, &sandbox).await?;
        let deleted = f
            .client
            .delete(f.url(&format!("/api/v1/conversations/{}", cut.id)))
            .header("origin", f.origin())
            .header("cookie", &cookie)
            .send()
            .await?;
        assert_eq!(deleted.status().as_u16(), 204);
        tokio::time::timeout(support::liveness(), async {
            while f.backend.destroys.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        assert!(f.backend.list().await?.is_empty());
        assert_eq!(f.backend.creates.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-572, GW-I-575
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_572_a_running_gateway_replaces_a_sandbox_that_stays_off_its_network(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (user, _) = f.admin().await?;
        let (cut, cut_link) = working(f, user.id).await?;
        let (other, other_link) = working(f, user.id).await?;
        let (lost, kept) = (sandbox_of(f, &cut).await?, sandbox_of(f, &other).await?);
        f.clock.freeze();
        take_address(f, &lost)?;
        a_pass(f, &lost).await?;
        f.clock.advance(Duration::from_secs(119));
        a_pass(f, &lost).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0, "not yet");
        f.clock.advance(Duration::from_secs(1));

        until_creates(f, 3).await?;
        drop(cut_link);
        // The open run goes on in the new sandbox, from what was stored, and ends there.
        f.forget_runtime(&cut.id)?;
        let mut runtime = f.runtime(&cut).await?;
        assert_ne!(runtime.sandbox.as_str(), lost.id);
        assert_eq!(runtime.config["last_stored_seq"], 1);
        for (seq, event) in [
            (
                2,
                Event::RunResumed {
                    run_id: "open".parse()?,
                    from_step: 1,
                },
            ),
            (
                3,
                Event::RunCompleted {
                    run_id: "open".parse()?,
                },
            ),
        ] {
            runtime.send(&frame(seq, event)).await?;
        }
        f.until_sequence(&cut.id, 3).await?;
        // Replaced once: two more passes of the workers make and remove nothing.
        for _ in 0..2 {
            f.clock.observed().await?;
        }
        f.gateway.sandboxes().reconcile().await?;
        assert_eq!(f.backend.creates.load(Ordering::SeqCst), 3);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        let live = f.backend.list().await?;
        assert_eq!(live.len(), 2, "one sandbox for each task");
        assert!(
            live.contains(&kept),
            "the other task's sandbox is untouched"
        );
        drop(other_link);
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
        let _linked = working(f, user.id).await?;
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
