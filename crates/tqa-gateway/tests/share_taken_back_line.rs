//! GW-I-487: a run whose person may no longer run it, waiting for a place after the gateway's start (GW-I-478's line),
//! ends there. The gateway starts with one place, held by Kim's run, and Lee's open run on Kim's shared workspace has
//! lost its sandbox and, as an earlier release left it, Lee's share. Until now nothing ended that run: each pass left it
//! waiting, its page showed it queued, and once the files were shared again it went on by itself.
//!
//! Now the pass ends it as a refused run ends (`run.cancelled`), without a sandbox or a place: it leaves the line, its
//! page isn't told it waits, and Sam's later task gets the place. Shared again, with Kim's idle sandbox there to give
//! way, Lee's old run stays ended, and Lee's next message starts a new one.
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;

use shared_files::{QUIET, World, end_run, has_sandbox, message, none_went_on, start_run, world};
use sqlx::PgPool;
use std::time::Instant;
use support::{Fixture, TestResult, liveness};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{ClientFrame, ConversationId, ServerFrame};

const FOUR: &str = "[sandbox]\nmax_live=4";
const ONE: &str = "[sandbox]\nmax_live=1";

/// What Lee lost before the start, as an earlier release left it: the share's row, or Lee switched off.
#[derive(Clone, Copy)]
enum Lost {
    Share,
    Person,
}

/// The task's latest run event.
async fn latest(f: &Fixture, id: &ConversationId) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT lifecycle FROM events WHERE conversation_id = $1::uuid AND lifecycle IS NOT NULL \
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(id.as_str())
    .fetch_optional(&f.pool)
    .await
}

fn open(last: Option<&str>) -> bool {
    matches!(last, Some("run.started" | "run.resumed"))
}

/// Runs passes of the queue until `done` holds, at most [`liveness`]; whether it did.
async fn within<F>(f: &Fixture, mut done: F) -> Result<bool, Box<dyn std::error::Error>>
where
    F: AsyncFnMut() -> Result<bool, Box<dyn std::error::Error>>,
{
    let started = Instant::now();
    while !done().await? {
        if started.elapsed() >= liveness() {
            return Ok(false);
        }
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Ok(true)
}

async fn run_ends(f: &Fixture, id: &ConversationId) -> Result<bool, Box<dyn std::error::Error>> {
    within(f, async || Ok(!open(latest(f, id).await?.as_deref()))).await
}

async fn gets_sandbox(
    f: &Fixture,
    id: &ConversationId,
) -> Result<bool, Box<dyn std::error::Error>> {
    within(f, async || Ok(has_sandbox(f, id).await?)).await
}

/// Kim's own task holds the one place with an open run; Lee's open run on the shared workspace lost its sandbox
/// (`record`: its record stays, as on a host that lost it; else it goes too) and `taken` what let Lee run it. The gateway
/// starts with one place; Kim's runtime, dialling again.
async fn place_held(
    f: &mut Fixture,
    w: &World,
    record: bool,
    taken: Lost,
) -> Result<(ConversationId, support::runtime::Runtime), Box<dyn std::error::Error>> {
    let holder = f.conversation(w.kim.id).await?.id;
    let mut held = f.runtime_for(&holder).await?;
    start_run(f, (&holder, &mut held), (1, "run-1")).await?;
    let mut lees = f.runtime_for(&w.lees).await?;
    start_run(f, (&w.lees, &mut lees), (1, "run-1")).await?;
    match taken {
        Lost::Share => w.taken_back_by_an_earlier_release(f).await?,
        Lost::Person => {
            sqlx::query("UPDATE users SET disabled_at = now() WHERE id = $1")
                .bind(w.lee.id)
                .execute(&f.pool)
                .await?;
        }
    }
    f.gateway.cancel();
    for handle in f.backend.list().await? {
        if handle.conversation_id == w.lees {
            f.backend.lose(&handle).await?;
        }
    }
    if !record {
        sqlx::query("DELETE FROM sandbox_instances WHERE conversation_id::text = $1")
            .bind(w.lees.as_str())
            .execute(&f.pool)
            .await?;
    }
    drop((held, lees));
    f.reconfigure(ONE)?;
    f.restart().await?;
    let held = f.runtime_for(&holder).await?;
    Ok((holder, held))
}

/// What is wrong with Lee's page: opened now, it must not say the task waits, nor be told so meanwhile.
async fn page_waits(f: &Fixture, w: &World) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut wrong = Vec::new();
    let mut page = f.stream(&w.lees, &w.lee.cookie, 0).await?;
    if let Some(ahead) = page.initial_queue {
        wrong.push(format!("Lee's page opens queued, {ahead} ahead"));
    }
    let until = Instant::now() + QUIET;
    while let Ok(frame) = tokio::time::timeout_at(until.into(), page.next()).await {
        if let (
            _,
            ServerFrame::SessionReady {
                queue: Some(queue), ..
            },
        ) = frame?
        {
            wrong.push(format!("Lee's page was told it waits: {queue:?}"));
        }
    }
    Ok(wrong)
}

/// The run ends at the first passes, waits nowhere, and Sam's later task gets the place once Kim's run is done.
async fn ends_in_the_line(pool: PgPool, record: bool, taken: Lost) -> TestResult {
    Box::pin(support::run_restarting_with(pool, None, FOUR, async |f| {
        let w = world(f).await?;
        let later = f.conversation(w.sam.id).await?.id;
        let (holder, mut held) = place_held(f, &w, record, taken).await?;
        let mut wrong = Vec::new();
        if !run_ends(f, &w.lees).await? {
            wrong.push("Lee's run is still open while it waits for the place".to_owned());
        }
        let last = latest(f, &w.lees).await?;
        if !open(last.as_deref()) && last.as_deref() != Some("run.cancelled") {
            wrong.push(format!(
                "Lee's run ended as {last:?}, not as a refused run does"
            ));
        }
        // A person switched off has no page to open any more.
        if matches!(taken, Lost::Share) {
            wrong.extend(page_waits(f, &w).await?);
        }
        message(f, &w.sam, &later, "work").await?;
        end_run(&mut held, (2, "run-1")).await?;
        f.until_sequence(&holder, 2).await?;
        if !gets_sandbox(f, &later).await? {
            wrong.push("Sam's later task got no place".to_owned());
        }
        if has_sandbox(f, &w.lees).await? {
            wrong.push("Lee's task has a sandbox on the files".to_owned());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-487
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_487_a_refused_run_waiting_for_a_place_ends_record_kept(pool: PgPool) -> TestResult {
    ends_in_the_line(pool, true, Lost::Share).await
}

// TEST: GW-I-487
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_487_a_refused_run_waiting_for_a_place_ends_record_gone(pool: PgPool) -> TestResult {
    ends_in_the_line(pool, false, Lost::Share).await
}

// TEST: GW-I-487
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_487_a_switched_off_person_s_run_waiting_for_a_place_ends(pool: PgPool) -> TestResult {
    ends_in_the_line(pool, false, Lost::Person).await
}

/// The next turn the runtime is given, within [`liveness`].
async fn turn(
    runtime: &mut support::runtime::Runtime,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let until = Instant::now() + liveness();
    while let Some(wait) = until.checked_duration_since(Instant::now()) {
        match runtime.try_action(wait).await? {
            Some(ClientFrame::UserMessage { text, .. }) => return Ok(Some(text)),
            Some(_) => {}
            None => break,
        }
    }
    Ok(None)
}

/// Kim's run ends, so its idle sandbox gives the place to whoever waits; then the files are shared with Lee again.
async fn shared_again_old_run_stays_ended(pool: PgPool, record: bool) -> TestResult {
    Box::pin(support::run_restarting_with(pool, None, FOUR, async |f| {
        let w = world(f).await?;
        let (holder, mut held) = place_held(f, &w, record, Lost::Share).await?;
        end_run(&mut held, (2, "run-1")).await?;
        f.until_sequence(&holder, 2).await?;
        let mut wrong = Vec::new();
        w.share_again(f).await?;
        if gets_sandbox(f, &w.lees).await? {
            wrong.push("shared again, Lee's old run got a sandbox by itself".to_owned());
        }
        let last = latest(f, &w.lees).await?;
        if open(last.as_deref()) {
            wrong.push(format!(
                "shared again, Lee's old run reads as going: {last:?}"
            ));
        }
        message(f, &w.lee, &w.lees, "hello again").await?;
        if gets_sandbox(f, &w.lees).await? {
            f.forget_runtime(&w.lees)?;
            let mut runtime = f.runtime_of_sandbox(&w.lees).await?;
            let next = turn(&mut runtime).await?;
            if next.as_deref() != Some("hello again") {
                wrong.push(format!("Lee's next message reached the task as {next:?}"));
            }
        } else {
            wrong.push("Lee's next message got no sandbox".to_owned());
        }
        drop(held);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-487
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_487_shared_again_the_old_run_stays_ended_record_kept(pool: PgPool) -> TestResult {
    shared_again_old_run_stays_ended(pool, true).await
}

// TEST: GW-I-487
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_487_shared_again_the_old_run_stays_ended_record_gone(pool: PgPool) -> TestResult {
    shared_again_old_run_stays_ended(pool, false).await
}
