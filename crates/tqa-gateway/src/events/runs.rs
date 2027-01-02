//! Run activity is a projection of stored lifecycle events, never a stored status (ADR-0016).
use super::EventStore;
use crate::{GatewayError, storage::Storage};
use sqlx::PgConnection;
use time::OffsetDateTime;
use tqa_types::{ConversationId, Event, SandboxState, ServerFrame};
use uuid::Uuid;

/// The lifecycle position of a conversation's latest run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RunActivity {
    /// No run has started.
    None,
    /// The latest run started or resumed and has no terminal event yet.
    Active,
    /// The latest run has its terminal event.
    Ended,
}

impl RunActivity {
    /// The client-facing state of a registered sandbox with this run activity.
    pub(crate) const fn registered_state(self) -> SandboxState {
        match self {
            Self::None => SandboxState::Ready,
            Self::Active => SandboxState::Busy,
            Self::Ended => SandboxState::Idle,
        }
    }

    /// The run has not finished, so its route and environment must not change.
    pub(crate) const fn unfinished(self) -> bool {
        matches!(self, Self::Active)
    }
}

/// Reads the latest run lifecycle event through the partial lifecycle index, inside any executor, so a
/// caller holding the conversation lock sees a decision that no concurrent append can change.
///
/// # Errors
/// Fails on a storage error.
pub(crate) async fn run_activity(
    executor: impl sqlx::PgExecutor<'_>,
    id: uuid::Uuid,
) -> Result<RunActivity, GatewayError> {
    let latest = sqlx::query_scalar!(
        "SELECT lifecycle FROM events WHERE conversation_id=$1 AND lifecycle IS NOT NULL ORDER BY seq DESC LIMIT 1",
        id
    )
    .fetch_optional(executor)
    .await?;
    Ok(match latest.flatten().as_deref() {
        None => RunActivity::None,
        Some("run.started" | "run.resumed") => RunActivity::Active,
        Some(_) => RunActivity::Ended,
    })
}

/// A message in a task's journal, whoever sent it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Message {
    pub seq: i64,
    /// When the gateway stored it.
    pub at: OffsetDateTime,
    /// `false` when its event is kept as a file that can't be read, so that it may be another event.
    pub read: bool,
}

/// The messages of `task` after one place in its journal and before another, in order: the one way to know a message
/// whatever its size (GW-I-633). An event over the size kept in the table, or with a zero byte, is a file there, and the
/// row doesn't say what it is; such files are read, but only of events outside any run, as a message always is. One that
/// can't be read counts as a message: answered late is better than done twice.
///
/// # Errors
/// Fails on a storage error of the database.
pub(crate) async fn messages(
    connection: &mut PgConnection,
    storage: &Storage,
    task: Uuid,
    (after, before): (i64, Option<i64>),
) -> Result<Vec<Message>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT seq, created_at, blob_key FROM events WHERE conversation_id=$1 AND seq>$2 \
         AND ($3::bigint IS NULL OR seq<$3) AND (frame->'event'->>'type'='message.user' \
         OR (frame IS NULL AND run_id IS NULL)) ORDER BY seq",
        task,
        after,
        before
    )
    .fetch_all(connection)
    .await?;
    let mut found = Vec::new();
    for row in rows {
        let read = match row.blob_key {
            None => true,
            Some(key) => match is_message(storage, task, row.seq, &key).await {
                Some(false) => continue,
                Some(true) => true,
                None => {
                    tracing::warn!(conversation_id = %task, seq = row.seq,
                        "an event kept as a file can't be read; it counts as a message");
                    false
                }
            },
        };
        found.push(Message {
            seq: row.seq,
            at: row.created_at,
            read,
        });
    }
    Ok(found)
}

/// Whether the event kept as the file `key` is a message; `None` when it can't be read.
async fn is_message(storage: &Storage, task: Uuid, seq: i64, key: &str) -> Option<bool> {
    let bytes = storage.read_blob(task, seq, key).await.ok()?;
    let frame = ServerFrame::parse(&bytes).ok()?;
    Some(matches!(
        frame,
        ServerFrame::Event {
            event: Event::MessageUser { .. },
            ..
        }
    ))
}

/// The messages at the journal's end that no run was started for, as a runtime that resumes asks it
/// (`tqa_context`, GW-I-559): its next runtime starts that run.
///
/// # Errors
/// As [`messages`].
pub(crate) async fn unanswered(
    connection: &mut PgConnection,
    storage: &Storage,
    task: Uuid,
) -> Result<Vec<Message>, GatewayError> {
    let started = sqlx::query_scalar!(
        "SELECT MAX(seq) FROM events WHERE conversation_id=$1 AND lifecycle='run.started'",
        task
    )
    .fetch_one(&mut *connection)
    .await?;
    messages(connection, storage, task, (started.unwrap_or(0), None)).await
}

/// Of `tasks`, those whose unanswered message may be kept as a file. For the admission pass, which asks often: it reads one
/// file a task at most, and none for a task without such an event after its last run's start. A task with several counts
/// unread: at worst its next sandbox finds nothing to do and goes when idle.
///
/// # Errors
/// As [`messages`].
pub(crate) async fn unanswered_files(
    connection: &mut PgConnection,
    storage: &Storage,
    tasks: &[Uuid],
) -> Result<Vec<Uuid>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT t.id AS \"id!\", MIN(e.seq) AS \"first!\", COUNT(*) AS \"files!\" FROM UNNEST($1::uuid[]) AS t(id) \
         JOIN events e ON e.conversation_id=t.id AND e.frame IS NULL AND e.run_id IS NULL \
         AND e.seq>COALESCE((SELECT MAX(s.seq) FROM events s WHERE s.conversation_id=t.id \
         AND s.lifecycle='run.started'),0) GROUP BY t.id",
        tasks
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut found = Vec::new();
    for row in rows {
        let only = (row.first - 1, Some(row.first + 1));
        if row.files > 1
            || !messages(&mut *connection, storage, row.id, only)
                .await?
                .is_empty()
        {
            found.push(row.id);
        }
    }
    Ok(found)
}

/// The message that a run which failed or was stopped had to answer.
pub(crate) struct CutShort {
    /// Its place in the journal, and when the gateway stored it.
    pub seq: i64,
    pub at: OffsetDateTime,
    pub text: String,
    pub origin: Option<Box<tqa_types::TurnOrigin>>,
    /// Whether the run failed, rather than was stopped.
    pub failed: bool,
}

/// The most events read between a run's start and the lifecycle event before it: a few messages, a watcher's words.
const BEFORE_A_RUN: i64 = 200;

/// The message of `task`'s run that `ended` at that place, else of its last one, if that run failed or was stopped within the
/// last `within` seconds. A message stands
/// right before its run's start, so only what lies between that and the lifecycle event before it is read, found through
/// the lifecycle index: never the run's own events, which may be a hundred thousand. A message kept as a file is read as
/// [`messages`] does; one that can't be read is passed over.
///
/// # Errors
/// Fails on a storage error of the database.
pub(crate) async fn cut_short(
    connection: &mut PgConnection,
    storage: &Storage,
    task: Uuid,
    (ended, within): (Option<i64>, f64),
) -> Result<Option<CutShort>, GatewayError> {
    let Some(last) = sqlx::query!(
        "SELECT seq, lifecycle AS \"lifecycle!\", created_at > CURRENT_TIMESTAMP - make_interval(secs => $2::double precision) \
         AS \"recent!\" FROM events WHERE conversation_id=$1 AND lifecycle IS NOT NULL AND seq<=COALESCE($3,seq) ORDER BY seq DESC LIMIT 1",
        task,
        within,
        ended
    )
    .fetch_optional(&mut *connection)
    .await?
    .filter(|last| last.recent && matches!(last.lifecycle.as_str(), "run.failed" | "run.cancelled"))
    else {
        return Ok(None);
    };
    let rows = sqlx::query!(
        "WITH began AS (SELECT MAX(seq) AS seq FROM events WHERE conversation_id=$1 AND lifecycle='run.started' AND seq<$3) \
         SELECT e.seq, e.created_at, e.frame, e.blob_key FROM began, LATERAL (SELECT q.seq, q.created_at, q.frame, q.blob_key \
         FROM events q WHERE q.conversation_id=$1 AND q.seq<began.seq AND q.seq>COALESCE((SELECT MAX(p.seq) FROM events p \
         WHERE p.conversation_id=$1 AND p.lifecycle IS NOT NULL AND p.seq<began.seq),0) ORDER BY q.seq DESC LIMIT $2) e \
         WHERE e.frame->'event'->>'type'='message.user' OR e.frame IS NULL ORDER BY e.seq DESC",
        task,
        BEFORE_A_RUN,
        last.seq
    )
    .fetch_all(connection)
    .await?;
    for row in rows {
        let frame = match (row.frame, row.blob_key) {
            (Some(frame), _) => serde_json::from_value::<ServerFrame>(frame).ok(),
            (None, Some(key)) => match storage.read_blob(task, row.seq, &key).await {
                Ok(bytes) => ServerFrame::parse(&bytes).ok(),
                Err(_) => None,
            },
            (None, None) => None,
        };
        if let Some(ServerFrame::Event {
            event: Event::MessageUser { text, origin, .. },
            ..
        }) = frame
        {
            return Ok(Some(CutShort {
                seq: row.seq,
                at: row.created_at,
                text,
                origin,
                failed: last.lifecycle == "run.failed",
            }));
        }
    }
    Ok(None)
}

impl EventStore {
    /// Reads the latest run lifecycle event through the partial lifecycle index.
    ///
    /// # Errors
    /// Fails on a malformed identifier or a bounded storage failure.
    pub(crate) async fn run_activity(
        &self,
        conversation: &ConversationId,
    ) -> Result<RunActivity, GatewayError> {
        let id = crate::conversations::uuid(conversation)?;
        crate::io::bounded(self.timeout, &self.cancel, run_activity(&self.pool, id)).await
    }
}

/// At most this many interrupted conversations are resumed by one start-up reconciliation.
pub(crate) const MAX_INTERRUPTED: i64 = 4096;

impl EventStore {
    /// Lists active conversations whose latest run has no terminal event and no sandbox record:
    /// runs a failure cleanup or a lost instance interrupted. Bounded by [`MAX_INTERRUPTED`].
    ///
    /// # Errors
    /// Fails on a bounded storage failure or a corrupt identifier.
    pub(crate) async fn interrupted_without_sandbox(
        &self,
    ) -> Result<Vec<ConversationId>, GatewayError> {
        let rows = crate::io::bounded(self.timeout, &self.cancel, async {
            Ok(sqlx::query_scalar!(
                "SELECT c.id FROM conversations c CROSS JOIN LATERAL (SELECT e.lifecycle AS kind FROM events e WHERE e.conversation_id=c.id AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1) latest WHERE c.state='active' AND latest.kind IN ('run.started','run.resumed') AND NOT EXISTS (SELECT 1 FROM sandbox_instances s WHERE s.conversation_id=c.id) ORDER BY c.id LIMIT $1",
                MAX_INTERRUPTED + 1
            )
            .fetch_all(&self.pool)
            .await?)
        })
        .await?;
        if rows.len() > usize::try_from(MAX_INTERRUPTED).map_err(|_| GatewayError::Busy)? {
            return Err(GatewayError::Busy);
        }
        rows.into_iter()
            .map(|id| {
                id.to_string()
                    .parse()
                    .map_err(|_| GatewayError::StoreUnavailable)
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;
