//! GW-I-633: a message is known as one whatever its size: also where the events' table holds only the place of its file.
//! GW-I-698: a run's end is looked at by its place, whatever has begun since.
use super::{cut_short, messages, unanswered_files};
use crate::{GatewayConfig, storage::Storage};
use sqlx::PgPool;
use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;
use tqa_types::{Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TEXT: &str = "Move this one too.";

async fn storage(root: &std::path::Path) -> Result<Storage> {
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    let config = GatewayConfig::from_toml(&format!(
        "listen='127.0.0.1:0'\npublic_origin='http://localhost'\nmodels_path='models.toml'\n[storage]\nroot='{}'",
        root.display()
    ))?;
    Ok(Storage::prepare(&config, CancellationToken::new()).await?)
}

async fn task(pool: &PgPool) -> Result<Uuid> {
    let (person, workspace, id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO users (id, email, password_hash, role) VALUES ($1, $2::text::citext, 'x', 'member')")
        .bind(person)
        .bind(format!("{person}@example.invalid"))
        .execute(pool)
        .await?;
    sqlx::query("INSERT INTO workspaces (id, owner_id, name) VALUES ($1, $2, 'w')")
        .bind(workspace)
        .bind(person)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO conversations (id, owner_id, title, model_route, backend, template, workspace_id) \
         VALUES ($1, $2, 'task', 'local', 'docker', 'workstation', $3)",
    )
    .bind(id)
    .bind(person)
    .bind(workspace)
    .execute(pool)
    .await?;
    Ok(id)
}

/// How an event is kept.
#[derive(Clone, Copy)]
enum Kept {
    InTable,
    AsFile,
    /// As a file that is gone.
    Lost,
}

/// Records `event` as the task's `seq`th.
async fn record(
    pool: &PgPool,
    storage: &Storage,
    (task, seq): (Uuid, i64),
    event: Event,
    kept: Kept,
) -> Result<()> {
    let run = match &event {
        Event::RunStarted { run_id }
        | Event::RunCompleted { run_id }
        | Event::RunCancelled { run_id } => Some(run_id.clone()),
        _ => None,
    };
    let lifecycle = match &event {
        Event::RunStarted { .. } => Some("run.started"),
        Event::RunCompleted { .. } => Some("run.completed"),
        Event::RunCancelled { .. } => Some("run.cancelled"),
        _ => None,
    };
    let frame = ServerFrame::Event {
        seq: u64::try_from(seq)?.into(),
        run_id: run.clone(),
        step: None,
        ts: "2026-12-25T12:00:00Z".into(),
        event,
    };
    let (inline, key) = match kept {
        Kept::InTable => (Some(serde_json::to_value(&frame)?), None),
        Kept::AsFile => {
            let bytes = serde_json::to_vec(&frame)?;
            (None, Some(storage.write_blob(task, seq, &bytes).await?))
        }
        Kept::Lost => (None, Some(format!("{task}/{seq}"))),
    };
    sqlx::query(
        "INSERT INTO events (conversation_id, seq, run_id, ts, frame, blob_key, lifecycle) \
         VALUES ($1, $2, $3, CURRENT_TIMESTAMP, $4, $5, $6)",
    )
    .bind(task)
    .bind(seq)
    .bind(run.map(|run| run.to_string()))
    .bind(inline)
    .bind(key)
    .bind(lifecycle)
    .execute(pool)
    .await?;
    Ok(())
}

fn message() -> Event {
    Event::MessageUser {
        text: TEXT.into(),
        attachments: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
    }
}

fn watcher_ended() -> Event {
    Event::WatcherEnded {
        watcher: "w1".into(),
        reason: tqa_types::WatcherEndReason::Exited,
        status: Some("exit status: 1\0".into()),
    }
}

/// The log of everything `future` logs.
async fn log_of<T>(future: impl Future<Output = T>) -> Result<(T, String)> {
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .map_err(|_| std::io::Error::other("capture lock"))?
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    let result = future.await;
    drop(guard);
    let log = capture.0.lock().map_err(|_| "capture lock")?.clone();
    Ok((result, String::from_utf8(log)?))
}

// TEST: GW-I-633
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_633_a_message_is_known_whatever_its_size(pool: PgPool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let storage = storage(root.path()).await?;
    let task = task(&pool).await?;
    for (seq, event, kept) in [
        (1, message(), Kept::InTable),
        (2, message(), Kept::AsFile),
        (3, watcher_ended(), Kept::AsFile),
        (4, message(), Kept::Lost),
    ] {
        record(&pool, &storage, (task, seq), event, kept).await?;
    }
    let mut connection = pool.acquire().await?;
    let (all, log) = log_of(messages(&mut connection, &storage, task, (0, None))).await?;
    let stored: Vec<time::OffsetDateTime> =
        sqlx::query_scalar("SELECT created_at FROM events WHERE conversation_id = $1 ORDER BY seq")
            .bind(task)
            .fetch_all(&pool)
            .await?;
    // The third is the watcher's end; the fourth's file is gone.
    assert_eq!(all?, [stored[0], stored[1], stored[3]]);
    // The log says which event of which task, and nothing of what it holds.
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(
        log.contains(&task.to_string()) && log.contains("seq=4"),
        "{log}"
    );
    assert!(!log.contains(TEXT), "{log}");
    let between = messages(&mut connection, &storage, task, (1, Some(4))).await?;
    assert_eq!(between, [stored[1]], "neither end is in it");
    Ok(())
}

// TEST: GW-I-633
/// An admission pass asks often, so it reads one file a task at most. Here every file is gone, so each try to read one is a
/// line in the log.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_633_a_pass_reads_one_file_a_task_at_most(pool: PgPool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let storage = storage(root.path()).await?;
    let started = || -> Result<Event> {
        Ok(Event::RunStarted {
            run_id: "r-1".parse()?,
        })
    };
    let (one, several, before_its_run, short, elsewhere) = (
        task(&pool).await?,
        task(&pool).await?,
        task(&pool).await?,
        task(&pool).await?,
        task(&pool).await?,
    );
    for (place, event, kept) in [
        ((one, 1), message(), Kept::Lost),
        ((several, 1), message(), Kept::Lost),
        ((several, 2), watcher_ended(), Kept::Lost),
        ((before_its_run, 1), message(), Kept::Lost),
        ((before_its_run, 2), started()?, Kept::InTable),
        ((short, 1), message(), Kept::InTable),
        ((elsewhere, 1), message(), Kept::Lost),
    ] {
        record(&pool, &storage, place, event, kept).await?;
    }
    let mut connection = pool.acquire().await?;
    // `elsewhere` doesn't wait in the line, so nobody asks for it.
    let line = [one, several, before_its_run, short];
    for pass in 1..=2 {
        let (found, log) = log_of(unanswered_files(&mut connection, &storage, &line)).await?;
        let mut found = found?;
        found.sort_unstable();
        let mut expected = vec![one, several];
        expected.sort_unstable();
        assert_eq!(found, expected, "pass {pass}");
        assert_eq!(log.lines().count(), 1, "pass {pass} read more: {log}");
        assert!(log.contains(&one.to_string()), "pass {pass}: {log}");
    }
    Ok(())
}

// TEST: GW-I-633
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_633_a_pass_takes_no_other_event_for_a_message(pool: PgPool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let storage = storage(root.path()).await?;
    let (long, ended) = (task(&pool).await?, task(&pool).await?);
    record(&pool, &storage, (long, 1), message(), Kept::AsFile).await?;
    record(&pool, &storage, (ended, 1), watcher_ended(), Kept::AsFile).await?;
    let mut connection = pool.acquire().await?;
    assert_eq!(
        unanswered_files(&mut connection, &storage, &[long, ended]).await?,
        [long]
    );
    Ok(())
}

// TEST: GW-I-698
/// A question's run is stopped, and the next message's run has begun before anyone looks: the question is still found by the
/// place of its run's end. Without that place only the last run counts.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_698_a_run_cut_short_is_found_after_the_next_one_began(pool: PgPool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let storage = storage(root.path()).await?;
    let task = task(&pool).await?;
    let (first, second): (tqa_types::RunId, tqa_types::RunId) = ("r-1".parse()?, "r-2".parse()?);
    let started = |run_id: &tqa_types::RunId| Event::RunStarted {
        run_id: run_id.clone(),
    };
    for (seq, event) in [
        (1, message()),
        (2, started(&first)),
        (3, Event::RunCancelled { run_id: first }),
        (4, message()),
        (5, started(&second)),
    ] {
        record(&pool, &storage, (task, seq), event, Kept::InTable).await?;
    }
    let mut connection = pool.acquire().await?;
    let found = cut_short(&mut connection, &storage, task, (Some(3), 60.0)).await?;
    assert_eq!(found.map(|cut| (cut.seq, cut.failed)), Some((1, false)));
    let last = cut_short(&mut connection, &storage, task, (None, 60.0)).await?;
    assert!(last.is_none(), "the last run goes on");
    Ok(())
}
