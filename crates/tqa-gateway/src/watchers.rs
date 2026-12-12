//! Watchers wake their task (ADR-0042), the gateway's side: a runtime's `task.wake` becomes the task's next turn,
//! marked as the watcher's, in the gateway's own words around what the watcher printed; `[tasks]
//! watcher_wakes_per_hour` bounds a task's wakes.
use crate::{GatewayError, app::State};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::Duration,
};
use tokio::{sync::mpsc, time::Instant};
use tqa_types::{ClientFrame, ConversationId, TurnOrigin, WatcherExit};

#[path = "watchers/sentence.rs"]
mod sentence;
pub(crate) use sentence::{exited, limited, printed};

/// The window the per-hour bound counts in.
const HOUR: Duration = Duration::from_hours(1);
/// The most lines of one wake, as the runtime sends them; more are counted as left out.
pub(crate) const WAKE_LINES: usize = 20;
/// The most bytes of one wake's lines.
pub(crate) const WAKE_BYTES: usize = 4096;
/// The most bytes of one line.
pub(crate) const LINE_BYTES: usize = 1024;
/// Past this many tasks the budgets drop those idle for an hour.
const BUDGETS_KEPT: usize = 1024;
/// How long a task's delivery worker waits for its next wake before it ends.
const WORKER_IDLE: Duration = Duration::from_mins(1);

/// A runtime's wake, as it sent it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wake {
    pub watcher: String,
    pub lines: Vec<String>,
    pub left_out: u32,
    pub exit: Option<WatcherExit>,
}

/// A task's wakes in the last hour, and when it was last told it reached the bound.
#[derive(Default)]
struct Budget {
    wakes: VecDeque<Instant>,
    told: Option<Instant>,
}

/// What a wake may do.
#[derive(Debug, PartialEq, Eq)]
enum Admit {
    /// It becomes a turn.
    Wake,
    /// It reached the bound: one turn says so.
    Limit,
    /// It is dropped.
    Drop,
}

static BUDGETS: LazyLock<Mutex<HashMap<ConversationId, Budget>>> = LazyLock::new(Mutex::default);
/// Each task's delivery worker, which sends its wakes one after another, in the order they came.
static QUEUES: LazyLock<Mutex<HashMap<ConversationId, mpsc::UnboundedSender<ClientFrame>>>> =
    LazyLock::new(Mutex::default);

/// Counts a wake of `conversation` against `limit` an hour (0: wakes are off).
fn admit(conversation: &ConversationId, limit: u32, now: Instant) -> Admit {
    if limit == 0 {
        return Admit::Drop;
    }
    let mut budgets = BUDGETS.lock().unwrap_or_else(PoisonError::into_inner);
    if budgets.len() > BUDGETS_KEPT {
        budgets.retain(|_, budget| {
            budget
                .wakes
                .back()
                .is_some_and(|last| now.saturating_duration_since(*last) < HOUR)
        });
    }
    let budget = budgets.entry(conversation.clone()).or_default();
    while budget
        .wakes
        .front()
        .is_some_and(|first| now.saturating_duration_since(*first) >= HOUR)
    {
        budget.wakes.pop_front();
    }
    if budget.wakes.len() < usize::try_from(limit).unwrap_or(usize::MAX) {
        budget.wakes.push_back(now);
        return Admit::Wake;
    }
    if budget
        .told
        .is_some_and(|told| now.saturating_duration_since(told) < HOUR)
    {
        return Admit::Drop;
    }
    budget.told = Some(now);
    Admit::Limit
}

/// A runtime's wake for `conversation`: counted against the bound, then sent as the task's next turn in the background
/// (never holding up the link it came on).
pub(crate) fn woke(state: &Arc<State>, conversation: &ConversationId, wake: Wake) {
    let limit = state.config.tasks.watcher_wakes_per_hour;
    let text = match admit(conversation, limit, Instant::now()) {
        Admit::Wake => match &wake.exit {
            Some(exit) => exited(&wake.watcher, exit),
            None => printed(&wake.watcher, &wake.lines, wake.left_out),
        },
        Admit::Limit => limited(limit),
        Admit::Drop => {
            tracing::info!(conversation_id = %conversation, "a watcher's wake was dropped: wakes are off or at their bound");
            return;
        }
    };
    let turn = ClientFrame::UserMessage {
        text,
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: Some(Box::new(TurnOrigin::Watcher {
            watcher: wake.watcher,
        })),
    };
    let mut queues = QUEUES.lock().unwrap_or_else(PoisonError::into_inner);
    let turn = match queues.get(conversation) {
        Some(queue) => match queue.send(turn) {
            Ok(()) => return,
            Err(mpsc::error::SendError(turn)) => turn,
        },
        None => turn,
    };
    let (queue, turns) = mpsc::unbounded_channel();
    // The bound above keeps the queue short: at most the hour's wakes and one word of the limit.
    if queue.send(turn).is_err() {
        return;
    }
    queues.insert(conversation.clone(), queue);
    let (state, id) = (Arc::clone(state), conversation.clone());
    let tasks = state.tasks.clone();
    tasks.spawn(work(state, id, turns));
}

/// Sends a task's wakes in order until none came for a while; it leaves the queue under the queues' lock, so a wake is
/// either in its channel or starts the next worker.
async fn work(
    state: Arc<State>,
    id: ConversationId,
    mut turns: mpsc::UnboundedReceiver<ClientFrame>,
) {
    loop {
        let next = tokio::select! {biased;
            () = state.cancel.cancelled() => return,
            next = tokio::time::timeout(WORKER_IDLE, turns.recv()) => next,
        };
        match next {
            Ok(Some(turn)) => {
                if let Err(error) = deliver(&state, &id, turn).await {
                    tracing::warn!(conversation_id = %id, code = error.code(), "a watcher's wake didn't become a turn");
                }
            }
            Ok(None) => return,
            Err(_) => {
                let mut queues = QUEUES.lock().unwrap_or_else(PoisonError::into_inner);
                if turns.is_empty() {
                    queues.remove(&id);
                    return;
                }
            }
        }
    }
}

/// Whether the task's sandbox runs a watcher: one whose start was journaled in this sandbox (give or take the clocks,
/// as the idle check counts) and whose end wasn't. Such a sandbox keeps its slot (ADR-0042).
///
/// # Errors
/// Storage failure.
pub(crate) async fn watching(
    pool: &sqlx::PgPool,
    conversation: uuid::Uuid,
) -> Result<bool, GatewayError> {
    let rows = sqlx::query!(
        "SELECT e.frame->'event'->>'type' AS \"kind!\", e.frame->'event'->>'watcher' AS \"watcher!\" FROM events e \
         JOIN sandbox_instances s ON s.conversation_id = e.conversation_id WHERE e.conversation_id = $1 \
         AND e.ts >= s.created_at - interval '30 seconds' \
         AND e.frame->'event'->>'type' IN ('watcher.started', 'watcher.ended') ORDER BY e.seq",
        conversation
    )
    .fetch_all(pool)
    .await?;
    let mut live = std::collections::BTreeSet::new();
    for row in rows {
        if row.kind == "watcher.started" {
            live.insert(row.watcher);
        } else {
            live.remove(&row.watcher);
        }
    }
    Ok(!live.is_empty())
}

/// Sends `turn` as the task's owner's, under a key of its own: it waits behind a run in progress as any message does.
async fn deliver(
    state: &State,
    id: &ConversationId,
    turn: ClientFrame,
) -> Result<(), GatewayError> {
    let owner = sqlx::query_scalar!(
        "SELECT owner_id FROM conversations WHERE id = $1",
        crate::conversations::uuid(id)?
    )
    .fetch_one(&state.pool)
    .await?;
    let user = crate::teams::first_turn::person(state, owner).await?;
    let key = format!("watcher-wake:{}", uuid::Uuid::now_v7().simple());
    crate::actions::send_turn(state, &user, id, (&key, turn), None).await?;
    Ok(())
}

#[cfg(test)]
#[path = "watchers/tests.rs"]
mod tests;
