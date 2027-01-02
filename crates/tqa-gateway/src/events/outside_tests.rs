//! GW-I-490: the run's end that the gateway writes itself is written once, however many ends of the same task overlap,
//! and never for a task that may run again: its new run goes on.
use crate::{
    GatewayConfig,
    events::{EventStore, StoreResources},
    storage::Storage,
    telemetry::Telemetry,
};
use sqlx::PgPool;
use std::{os::unix::fs::PermissionsExt, sync::Arc};
use tokio_util::sync::CancellationToken;
use tqa_types::{ConversationId, Event, RunId, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Tasks per case, each asked for its end this many times at once.
const TASKS: usize = 12;
const AT_ONCE: usize = 8;
/// Between the starts of two of a task's ends.
const SPACING: std::time::Duration = std::time::Duration::from_micros(500);

async fn store(pool: &PgPool, root: &std::path::Path) -> Result<EventStore> {
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    let config = GatewayConfig::from_toml(&format!(
        "listen='127.0.0.1:0'\npublic_origin='http://localhost'\nmodels_path='models.toml'\n[storage]\nroot='{}'",
        root.display()
    ))?;
    let cancel = CancellationToken::new();
    let storage = Storage::prepare(&config, cancel.clone()).await?;
    Ok(EventStore::new(
        &config,
        StoreResources {
            pool: pool.clone(),
            storage,
            cancel,
            telemetry: Arc::new(Telemetry::new()?),
        },
    ))
}

/// A task of its own person's workspace; with `may_run` false, its person is switched off.
async fn task(pool: &PgPool, may_run: bool) -> Result<ConversationId> {
    let person = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, email, password_hash, role, disabled_at) \
         VALUES ($1, $2::text::citext, 'x', 'member', CASE WHEN $3 THEN NULL ELSE CURRENT_TIMESTAMP END)",
    )
    .bind(person)
    .bind(format!("{person}@example.invalid"))
    .bind(may_run)
    .execute(pool)
    .await?;
    let workspace = Uuid::now_v7();
    sqlx::query("INSERT INTO workspaces (id, owner_id, name) VALUES ($1, $2, 'w')")
        .bind(workspace)
        .bind(person)
        .execute(pool)
        .await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO conversations (id, owner_id, title, model_route, backend, template, workspace_id) \
         VALUES ($1, $2, 'task', 'local', 'docker', 'workstation', $3)",
    )
    .bind(id)
    .bind(person)
    .bind(workspace)
    .execute(pool)
    .await?;
    Ok(id.to_string().parse()?)
}

fn frame(seq: u64, run: Option<&str>, event: Event) -> Result<ServerFrame> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: run.map(str::parse).transpose()?,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    })
}

fn started(seq: u64, run: &str) -> Result<ServerFrame> {
    frame(
        seq,
        Some(run),
        Event::RunStarted {
            run_id: run.parse()?,
        },
    )
}

fn cancelled(seq: u64, run: &str) -> Result<ServerFrame> {
    frame(
        seq,
        Some(run),
        Event::RunCancelled {
            run_id: run.parse()?,
            cause: None,
        },
    )
}

fn said(seq: u64, text: &str) -> Result<ServerFrame> {
    frame(
        seq,
        None,
        Event::MessageUser {
            text: text.into(),
            attachments: vec![],
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
        },
    )
}

/// Each run's starts and ends in the task's history, in order, and whether the history is contiguous from 1.
async fn lifecycle(events: &EventStore, id: &ConversationId) -> Result<(Vec<String>, bool)> {
    let frames = events.read(id, 0.into(), 200).await?;
    let mut seen = Vec::new();
    let mut contiguous = true;
    for (index, frame) in frames.iter().enumerate() {
        let ServerFrame::Event { seq, event, .. } = frame else {
            contiguous = false;
            continue;
        };
        contiguous &= *seq == u64::try_from(index + 1)?.into();
        match event {
            Event::RunStarted { run_id } => seen.push(format!("started {run_id}")),
            Event::RunCancelled { run_id, .. } => seen.push(format!("cancelled {run_id}")),
            _ => {}
        }
    }
    Ok((seen, contiguous))
}

/// Asks for the task's end `AT_ONCE` times at once, each a little after the one before, as the gateway's three ways to
/// end it come one after another; then once more, later.
async fn ended_at_once(events: &EventStore, id: &ConversationId) -> Result<()> {
    let asked = (0..AT_ONCE).map(|k| async move {
        tokio::time::sleep(SPACING * u32::try_from(k)?).await;
        events.end_run(id).await?;
        Ok::<(), Box<dyn std::error::Error>>(())
    });
    for result in futures::future::join_all(asked).await {
        result?;
    }
    events.end_run(id).await?;
    Ok(())
}

/// What is wrong with each task's history after its ends, against what it should hold.
async fn wrong_after_ends(
    events: &EventStore,
    tasks: &[ConversationId],
    due: &[String],
) -> Result<Vec<String>> {
    let ends = tasks.iter().map(|id| ended_at_once(events, id));
    for result in futures::future::join_all(ends).await {
        result?;
    }
    let mut wrong = Vec::new();
    for id in tasks {
        let (seen, contiguous) = lifecycle(events, id).await?;
        if seen != due || !contiguous {
            wrong.push(format!("{id}: {seen:?}, contiguous {contiguous}"));
        }
    }
    Ok(wrong)
}

// TEST: GW-I-490
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_490_an_open_run_gets_one_end_however_many_overlap(pool: PgPool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let events = store(&pool, root.path()).await?;
    let mut tasks = Vec::new();
    for _ in 0..TASKS {
        let id = task(&pool, false).await?;
        events
            .append(&id, said(1, "what does the oak table cost?")?)
            .await?;
        events.append(&id, started(2, "run-1")?).await?;
        tasks.push(id);
    }
    let due = ["started run-1".to_owned(), "cancelled run-1".to_owned()];
    let wrong = wrong_after_ends(&events, &tasks, &due).await?;
    assert!(wrong.is_empty(), "{} of {TASKS}: {wrong:#?}", wrong.len());
    Ok(())
}

// TEST: GW-I-490
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_490_a_message_without_its_run_gets_one_start_and_one_end(pool: PgPool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let events = store(&pool, root.path()).await?;
    let mut tasks = Vec::new();
    for _ in 0..TASKS {
        let id = task(&pool, false).await?;
        events
            .append(&id, said(1, "what does the oak table cost?")?)
            .await?;
        events.append(&id, started(2, "run-1")?).await?;
        events.append(&id, cancelled(3, "run-1")?).await?;
        events.append(&id, said(4, "then the chairs")?).await?;
        tasks.push(id);
    }
    // The run its runtime would have started for the message at 4 (tqa-core's `run_id_for_message`).
    let run: RunId = "r-4".parse()?;
    let due = [
        "started run-1".to_owned(),
        "cancelled run-1".to_owned(),
        format!("started {run}"),
        format!("cancelled {run}"),
    ];
    let wrong = wrong_after_ends(&events, &tasks, &due).await?;
    assert!(wrong.is_empty(), "{} of {TASKS}: {wrong:#?}", wrong.len());
    Ok(())
}

// TEST: GW-I-490
/// The end was asked while the task couldn't run; by the time it is written the task may run again (shared again). The
/// cut run is still ended: a runtime that found it open would resume it, tool calls and all.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_490_a_task_that_may_run_again_still_has_its_cut_run_ended(
    pool: PgPool,
) -> Result<()> {
    let root = tempfile::tempdir()?;
    let events = store(&pool, root.path()).await?;
    let id = task(&pool, true).await?;
    events
        .append(&id, said(1, "what does the oak table cost?")?)
        .await?;
    events.append(&id, started(2, "run-1")?).await?;
    events.end_run(&id).await?;
    let (seen, contiguous) = lifecycle(&events, &id).await?;
    assert_eq!(
        seen,
        ["started run-1", "cancelled run-1"],
        "the cut run was left to resume"
    );
    assert!(contiguous);
    Ok(())
}
