//! GW-I-556, GW-I-557 (found in review on 22 Dec 2026): a sandbox's retirement, idle or evicted for a waiting task, is
//! decided first and closed a moment later. A pin, or a kept desktop sign-in, set in between still keeps the sandbox.
//! The moment is made certain, not timed: the test's own transaction sets the switch and holds the task's row, so the
//! worker has read the task without it and waits for the row to close the sandbox; only then does the switch commit.
#[path = "support/fixture.rs"]
mod support;

use std::{sync::atomic::Ordering, time::Duration};

use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult, liveness};
use tqa_types::{ConversationId, Event, ServerFrame};
use uuid::Uuid;

const ONE_SLOT: &str = "[admission]\nslots=1\nper_user=1";

/// What keeps a sandbox past its idle time and from an eviction.
#[derive(Clone, Copy)]
enum Keeps {
    Pin,
    SignIn,
}

impl Keeps {
    fn set(self) -> &'static str {
        match self {
            Self::Pin => "UPDATE conversations SET pinned=$2 WHERE id=$1",
            Self::SignIn => "UPDATE conversations SET keep_sign_in=$2 WHERE id=$1",
        }
    }
}

/// `task` runs in a Desktop, which is what a sign-in can be kept in.
async fn desktop(f: &Fixture, task: &ConversationId) -> TestResult {
    sqlx::query("INSERT INTO templates (name,display_name,image,capabilities,is_default,version,last_set_by) VALUES ('desktop','Desktop',$1,'{shell,browser,desktop}',false,1,'admin')")
        .bind(format!("sha256:{}", "4".repeat(64)))
        .execute(&f.pool)
        .await?;
    sqlx::query("UPDATE conversations SET template='desktop' WHERE id=$1")
        .bind(Uuid::parse_str(task.as_str())?)
        .execute(&f.pool)
        .await?;
    Ok(())
}

/// `task`'s sandbox is about to be closed by `begin`; `keeps` commits while it waits for the task's row. Returns once
/// that closing has been decided, with the sandbox's phase.
async fn kept_meanwhile(
    f: &Fixture,
    task: &ConversationId,
    keeps: Keeps,
    begin: impl AsyncFnOnce() -> TestResult,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let id = Uuid::parse_str(task.as_str())?;
    let mut held = f.pool.begin().await?;
    sqlx::query(keeps.set())
        .bind(id)
        .bind(true)
        .execute(&mut *held)
        .await?;
    begin().await?;
    let (pid, started) = tokio::time::timeout(liveness(), async {
        loop {
            let closing: Option<(i32, String)> = sqlx::query_as(
                "SELECT pid, xact_start::text FROM pg_stat_activity WHERE datname = current_database() \
                 AND wait_event_type = 'Lock' AND query = 'SELECT id FROM conversations WHERE id=$1 FOR UPDATE'",
            )
            .fetch_optional(&f.pool)
            .await?;
            if let Some(closing) = closing {
                return Ok::<_, sqlx::Error>(closing);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| "no closing waited for the task's row")??;
    held.commit().await?;
    tokio::time::timeout(liveness(), async {
        while sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE pid = $1 AND xact_start::text = $2)",
        )
        .bind(pid)
        .bind(&started)
        .fetch_one(&f.pool)
        .await?
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, sqlx::Error>(())
    })
    .await
    .map_err(|_| "the closing never ended")??;
    Ok(
        sqlx::query_scalar("SELECT phase FROM sandbox_instances WHERE conversation_id=$1")
            .bind(id)
            .fetch_optional(&f.pool)
            .await?,
    )
}

async fn no_longer(f: &Fixture, task: &ConversationId, keeps: Keeps) -> TestResult {
    sqlx::query(keeps.set())
        .bind(Uuid::parse_str(task.as_str())?)
        .bind(false)
        .execute(&f.pool)
        .await?;
    Ok(())
}

/// Idle past its time, kept at the last moment; once nothing keeps it, it goes.
async fn idle_and_kept(f: &Fixture, keeps: Keeps) -> TestResult {
    let (user, _) = f.admin().await?;
    let task = f.conversation(user.id).await?;
    desktop(f, &task.id).await?;
    let _runtime = f.runtime(&task).await?;
    f.clock.freeze();
    f.clock.observed().await?;
    f.clock.observed().await?;
    let phase = kept_meanwhile(f, &task.id, keeps, async || {
        f.clock.advance(Duration::from_mins(10));
        Ok(())
    })
    .await?;
    assert_eq!(phase.as_deref(), Some("live"), "kept while it was closing");
    assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
    no_longer(f, &task.id, keeps).await?;
    f.clock.advance(Duration::from_mins(10));
    tokio::time::timeout(liveness(), async {
        while f.backend.destroys.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| "nothing keeps it any more, and it stayed")?;
    Ok(())
}

/// A run of `task` that ended with a clean reset: a Desktop that may give way.
async fn ran(
    f: &Fixture,
    runtime: &mut support::runtime::Runtime,
    task: &ConversationId,
) -> TestResult {
    let run_id: tqa_types::RunId = "r-1".parse()?;
    let events = [
        Event::RunStarted {
            run_id: run_id.clone(),
        },
        Event::RunCompleted {
            run_id: run_id.clone(),
        },
    ];
    for (seq, event) in (1_u64..).zip(events) {
        runtime
            .send(&ServerFrame::Event {
                seq: seq.into(),
                run_id: Some(run_id.clone()),
                step: None,
                ts: "2026-12-22T12:00:00Z".into(),
                event,
            })
            .await?;
    }
    f.until_sequence(task, 2).await?;
    runtime
        .send(&ServerFrame::ScreenReset {
            ok: true,
            ready: true,
            kept: false,
        })
        .await?;
    Ok(())
}

/// Picked to give its slot to a waiting task, kept at the last moment; once nothing keeps it, the waiting task starts.
async fn evicted_and_kept(f: &Fixture, keeps: Keeps) -> TestResult {
    let (user, cookie) = f.admin().await?;
    let task = f.conversation(user.id).await?;
    desktop(f, &task.id).await?;
    let mut runtime = f.runtime(&task).await?;
    ran(f, &mut runtime, &task.id).await?;
    let waiting = f.conversation(user.id).await?;
    let phase = kept_meanwhile(f, &task.id, keeps, async || {
        let accepted = f
            .action(
                &format!("/api/v1/conversations/{}/messages", waiting.id),
                &cookie,
                Some("waiting"),
                &json!({"text": "work"}),
            )
            .await?;
        assert_eq!(accepted.status(), 202);
        Ok(())
    })
    .await?;
    assert_eq!(phase.as_deref(), Some("live"), "kept while it was closing");
    for _ in 0..3 {
        f.gateway.sandboxes().admission_pass_now().await?;
    }
    assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
    assert!(f.backend.created(&waiting.id).is_none(), "it waits");
    no_longer(f, &task.id, keeps).await?;
    tokio::time::timeout(liveness(), async {
        while f.backend.created(&waiting.id).is_none() {
            f.gateway.sandboxes().admission_pass_now().await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| "nothing keeps it any more, and the waiting task got no slot")??;
    Ok(())
}

// TEST: GW-I-556
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_556_a_pin_set_while_the_idle_sandbox_closes_keeps_it(pool: PgPool) -> TestResult {
    support::run(pool, async |f| idle_and_kept(f, Keeps::Pin).await).await
}

// TEST: GW-I-556
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_556_a_pin_set_while_the_sandbox_is_evicted_keeps_it(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ONE_SLOT, async |f| {
        evicted_and_kept(f, Keeps::Pin).await
    })
    .await
}

// TEST: GW-I-557
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_557_a_sign_in_kept_while_the_idle_desktop_closes_keeps_it(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| idle_and_kept(f, Keeps::SignIn).await).await
}

// TEST: GW-I-557
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_557_a_sign_in_kept_while_the_desktop_is_evicted_keeps_it(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ONE_SLOT, async |f| {
        evicted_and_kept(f, Keeps::SignIn).await
    })
    .await
}
