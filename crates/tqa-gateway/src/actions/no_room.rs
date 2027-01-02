//! Turns that wait for room in a full workspace (GW-I-691). On Docker, a workspace past its limit takes no turn that no
//! person sent. An agent team's and a channel's wakes are sent again by their own passes; what a watcher printed, or that
//! another task's message wasn't answered, is told once, and was lost. It is stored `failed` and held, with no reason: no
//! other failed turn is without one, nothing starts a sandbox for it, and it becomes a waiting turn once there is room.
use super::store;
use crate::{GatewayError, app::State};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tqa_types::{ClientFrame, ConversationId};
use uuid::Uuid;

/// Why a full workspace refuses a turn, and the `cause` of one that waits for room in the task's list.
pub(crate) const REASON: &str = "workspace_quota";
/// How often the gateway looks whether there is room again: a workspace is measured after each run and as its sandbox ends.
const EVERY: Duration = Duration::from_secs(5);

/// How often the tasks are read from the store again. The first time finds those of before this start; later ones a turn whose
/// commit reached the database although nobody heard of it (GW-I-704).
const READ_AGAIN: Duration = Duration::from_mins(5);

/// The tasks something waits for room in, so that a look asks the store nothing while there is none.
#[derive(Default)]
pub(crate) struct Tasks {
    /// When they were last read from the store.
    read: Mutex<Option<Duration>>,
    /// How often a turn of the task was stored so: a look leaves out only a task that got none since it read (GW-I-701).
    tasks: Mutex<HashMap<Uuid, u64>>,
}

impl Tasks {
    /// Whether the store is to be read at `now`.
    fn read_due(&self, now: Duration) -> bool {
        self.read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none_or(|at| now.saturating_sub(at) >= READ_AGAIN)
    }

    fn read_at(&self, now: Duration) {
        *self.read.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
    }

    /// `task`'s turn is stored: called once that is committed.
    pub(crate) fn waits(&self, task: Uuid) {
        *self.lock().entry(task).or_default() += 1;
    }

    /// Nothing of `task` waited when the store was read, after its count was `seen`.
    fn none_waited(&self, task: Uuid, seen: u64) {
        let mut tasks = self.lock();
        if tasks.get(&task) == Some(&seen) {
            tasks.remove(&task);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, u64>> {
        self.tasks.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether `conversation`'s workspace takes no turn that no person sent, as `store::run_ready` has it.
///
/// # Errors
/// Storage failure.
pub(crate) async fn full(
    connection: &mut sqlx::PgConnection,
    conversation: Uuid,
    config: &crate::GatewayConfig,
) -> Result<bool, GatewayError> {
    let workspace = sqlx::query!(
        "SELECT COALESCE(w.size_bytes,0) AS \"size!\", w.quota_bytes, c.backend FROM workspaces w \
         JOIN conversations c ON c.workspace_id=w.id WHERE c.id=$1",
        conversation
    )
    .fetch_one(connection)
    .await?;
    let quota = crate::workspaces::quota(config, workspace.quota_bytes);
    Ok(workspace.backend != "firecracker"
        && u64::try_from(workspace.size).is_ok_and(|size| size > quota))
}

/// Whether a turn is told once only: the gateway's own (`wake`), of a watcher or of another task's message.
pub(super) fn told_once(wake: bool, frame: &ClientFrame) -> bool {
    wake && matches!(
        frame,
        ClientFrame::UserMessage {
            origin: Some(_),
            ..
        }
    )
}

/// Refuses one more turn that would wait for room in `conversation` past `most` of them.
///
/// # Errors
/// `429 messages_waiting`, storage failure.
pub(super) async fn space(
    transaction: &mut sqlx::PgConnection,
    conversation: Uuid,
    most: usize,
) -> Result<(), GatewayError> {
    let waiting = sqlx::query_scalar!(
        "SELECT count(*) AS \"waiting!\" FROM idempotency WHERE conversation_id=$1 AND execution_status='failed' AND execution_error IS NULL",
        conversation
    )
    .fetch_one(transaction)
    .await?;
    if usize::try_from(waiting).map_or(true, |waiting| waiting >= most) {
        return Err(GatewayError::MessagesWaiting);
    }
    Ok(())
}

/// Looks for room now, then every [`EVERY`].
pub(crate) fn start(state: &Arc<State>) {
    let owned = state.clone();
    state.tasks.spawn(async move {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut quiet = crate::sweep_quiet::Quiet::new("the look for room in full workspaces");
        loop {
            tokio::select! { biased;
                () = owned.cancel.cancelled() => break,
                _ = every.tick() => {}
            }
            let outcome = pass(&owned).await;
            if !owned.cancel.is_cancelled() {
                quiet.note(&outcome, tokio::time::Instant::now());
            }
        }
    });
}

/// Lets the turns go of every task whose workspace has room again.
async fn pass(state: &State) -> Result<(), GatewayError> {
    let now = state.manager.now();
    if state.no_room.read_due(now) {
        let found = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
            Ok(sqlx::query_scalar!(
                "SELECT DISTINCT conversation_id AS \"task!\" FROM idempotency \
                 WHERE execution_status='failed' AND execution_error IS NULL AND held AND conversation_id IS NOT NULL"
            )
            .fetch_all(&state.pool)
            .await?)
        })
        .await?;
        for task in found {
            state.no_room.waits(task);
        }
        state.no_room.read_at(now);
    }
    // Before the store is read: what is stored from here on changes its task's count.
    let seen = state.no_room.lock().clone();
    if seen.is_empty() {
        return Ok(());
    }
    let tasks: Vec<Uuid> = seen.keys().copied().collect();
    let default = i64::try_from(state.config.workspaces.quota_bytes).unwrap_or(i64::MAX);
    let waiting = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query!(
            "SELECT c.id, w.state='ready' AND COALESCE(w.size_bytes,0)<=COALESCE(w.quota_bytes,$2) AS \"room!\" \
             FROM conversations c JOIN workspaces w ON w.id=c.workspace_id WHERE c.id=ANY($1) AND c.state='active' \
             AND EXISTS(SELECT 1 FROM idempotency i WHERE i.conversation_id=c.id AND i.execution_status='failed' AND i.execution_error IS NULL AND i.held)",
            &tasks,
            default
        )
        .fetch_all(&state.pool)
        .await?)
    })
    .await?;
    for (task, seen) in seen {
        match waiting.iter().find(|row| row.id == task) {
            Some(row) if !row.room => {}
            // Cancelled meanwhile, or its task deleted.
            None => state.no_room.none_waited(task, seen),
            // Out first: one stored from here on puts its task in again.
            Some(_) => {
                state.no_room.lock().remove(&task);
                if let Err(error) = go(state, task).await {
                    state.no_room.waits(task);
                    tracing::warn!(conversation_id = %task, code = error.code(), "what waited for room didn't go; next pass");
                }
            }
        }
    }
    Ok(())
}

/// The turns of `task` that waited for room wait like any other from now on, in their order.
async fn go(state: &State, task: Uuid) -> Result<(), GatewayError> {
    let id: ConversationId = task
        .to_string()
        .parse()
        .map_err(|_| GatewayError::StoreUnavailable)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        let active = sqlx::query_scalar!(
            "SELECT state FROM conversations WHERE id=$1 FOR UPDATE",
            task
        )
        .fetch_optional(&mut *transaction)
        .await?;
        if active.as_deref() != Some("active") {
            return Ok(());
        }
        // Behind a refused run a watcher's reports wait with the others: they would be refused as well (GW-I-727).
        if crate::watchers::waiting::refused(&mut transaction, task).await? {
            // The lock of the places, then the rows, as a cancel takes them (GW-I-734).
            crate::db::queue(
                &mut transaction,
                crate::db::Queue::Key(crate::watchers::waiting::PLACES),
            )
            .await?;
            sqlx::query!(
                "UPDATE idempotency SET execution_status='waiting',held=false,updated_at=CURRENT_TIMESTAMP \
                 WHERE conversation_id=$1 AND execution_status='failed' AND execution_error IS NULL AND held \
                 AND (key LIKE 'watcher-wake:%' OR key LIKE 'watchers-ended:%')",
                task
            )
            .execute(&mut *transaction)
            .await?;
            let more = sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='failed' \
                 AND execution_error IS NULL AND held) AS \"more!\"",
                task
            )
            .fetch_one(&mut *transaction)
            .await?;
            if !more {
                transaction.commit().await?;
                return Ok(());
            }
        }
        let (admission, _slot) = state.manager.admit(&mut transaction, task).await?;
        let gone = sqlx::query!(
            "UPDATE idempotency SET execution_status='queued',updated_at=CURRENT_TIMESTAMP \
             WHERE conversation_id=$1 AND execution_status='failed' AND execution_error IS NULL AND held",
            task
        )
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        // Cancelled since the look: no sandbox is asked for.
        if gone == 0 {
            transaction.rollback().await?;
            return Ok(());
        }
        transaction.commit().await?;
        store::begin(state, &id, &admission)
    })
    .await?;
    super::held::publish(&state.pool, &state.events, &id, None).await
}
