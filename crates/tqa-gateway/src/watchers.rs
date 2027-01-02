//! Watchers wake their task (ADR-0042), the gateway's side: a runtime's journaled `watcher.woke` becomes the task's
//! next turn, marked as the watcher's, in the gateway's own words around what the watcher printed; `[tasks]
//! watcher_wakes_per_hour` bounds a task's wakes. The person lists a task's running watchers and stops them. A sandbox
//! that ends under running watchers without its runtime's word on them wakes the task too (GW-I-428). After a failed run
//! what wakes the task waits ([`waiting`], ADR-0048).
use crate::{GatewayError, app::State, auth::Authz, conversations::idempotent::Keyed};
use axum::{
    Json,
    extract::Path,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::Duration,
};
use tokio::{sync::mpsc, time::Instant};
use tqa_types::{ClientFrame, ConversationId, ServerFrame, TurnOrigin, WatcherExit};

#[path = "watchers/now.rs"]
pub(crate) mod now;
#[path = "watchers/sentence.rs"]
mod sentence;
#[path = "watchers/waiting.rs"]
pub(crate) mod waiting;
pub(crate) use sentence::{SandboxEnd, exited, limited, printed, sandbox_ended};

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

/// A runtime's wake, as it journaled it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wake {
    pub watcher: String,
    pub lines: Vec<String>,
    pub left_out: u32,
    pub exit: Option<WatcherExit>,
    /// Its journal sequence: the turn's key, so a wake journaled again (a replay after an uncertain append) is sent once.
    pub seq: tqa_types::Seq,
}

/// A task's wakes in the last hour, each with its journal sequence, and the one that last told it of the bound. A wake can
/// come twice, live and as one [`recover`] found without a turn; it is one turn, by its key, and counts once (GW-U-352).
#[derive(Default)]
struct Budget {
    wakes: VecDeque<(Instant, Option<tqa_types::Seq>)>,
    told: Option<(Instant, Option<tqa_types::Seq>)>,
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
/// A task's turns to send, each under its own key.
type Turns = mpsc::UnboundedSender<(String, ClientFrame)>;
/// Each task's delivery worker, which sends its wakes (each under its own key) one after another, in the order they came.
static QUEUES: LazyLock<Mutex<HashMap<ConversationId, Turns>>> = LazyLock::new(Mutex::default);

/// Counts a wake of `conversation` against `limit` an hour (0: wakes are off); the one at `seq` only once.
fn admit(
    conversation: &ConversationId,
    limit: u32,
    seq: Option<tqa_types::Seq>,
    now: Instant,
) -> Admit {
    if limit == 0 {
        return Admit::Drop;
    }
    let mut budgets = BUDGETS.lock().unwrap_or_else(PoisonError::into_inner);
    if budgets.len() > BUDGETS_KEPT {
        budgets.retain(|_, budget| {
            budget
                .wakes
                .back()
                .is_some_and(|(last, _)| now.saturating_duration_since(*last) < HOUR)
        });
    }
    let budget = budgets.entry(conversation.clone()).or_default();
    while budget
        .wakes
        .front()
        .is_some_and(|(first, _)| now.saturating_duration_since(*first) >= HOUR)
    {
        budget.wakes.pop_front();
    }
    // Here before: what was said of it then.
    if seq.is_some() && budget.wakes.iter().any(|(_, counted)| *counted == seq) {
        return Admit::Wake;
    }
    if budget.wakes.len() < usize::try_from(limit).unwrap_or(usize::MAX) {
        budget.wakes.push_back((now, seq));
        return Admit::Wake;
    }
    if budget
        .told
        .is_some_and(|(told, _)| now.saturating_duration_since(told) < HOUR)
    {
        let again = seq.is_some() && budget.told.is_some_and(|(_, last)| last == seq);
        return if again { Admit::Limit } else { Admit::Drop };
    }
    budget.told = Some((now, seq));
    Admit::Limit
}

/// A runtime's wake for `conversation`: counted against the bound, then sent as the task's next turn in the background
/// (never holding up the link it came on).
pub(crate) fn woke(state: &Arc<State>, conversation: &ConversationId, wake: Wake) {
    let limit = state.config.tasks.watcher_wakes_per_hour;
    let text = match admit(conversation, limit, Some(wake.seq), Instant::now()) {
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
    let key = format!("watcher-wake:{conversation}:{}", wake.seq);
    enqueue(state, conversation, key, text, wake.watcher);
}

/// The start of a sandbox's end notice's turn key: one turn per sandbox, and never withdrawn as a stopped watcher's
/// wake would be (GW-I-423), since a later sandbox's watchers take the same ids.
pub(crate) const ENDED_KEY: &str = "watchers-ended:";

/// A sandbox that ended under running watchers, read before its record went (GW-I-428).
#[derive(Debug)]
pub(crate) struct Ended {
    pub conversation: ConversationId,
    /// The sandbox's id: the turn's key, so its end is told once.
    pub sandbox: String,
    /// The watchers still running in it, oldest first (never empty).
    pub watchers: Vec<Running>,
    pub end: SandboxEnd,
}

/// Tells each task whose sandbox ended under running watchers, as the sandbox manager reports them (GW-I-428).
pub(crate) async fn tell_ended(state: Arc<State>, mut queue: mpsc::UnboundedReceiver<Ended>) {
    loop {
        let next = tokio::select! {
            () = state.cancel.cancelled() => return,
            next = queue.recv() => next,
        };
        let Some(ended) = next else { return };
        told_ended(&state, &ended);
    }
}

/// A sandbox's end under running watchers, counted against the bound as a wake: one turn, marked as the first
/// watcher's, names them all, says why and how to start them again (the owner's decision of 14 Dec 2026: the agent
/// starts them again itself).
fn told_ended(state: &Arc<State>, ended: &Ended) {
    let Some(first) = ended.watchers.first() else {
        return;
    };
    let limit = state.config.tasks.watcher_wakes_per_hour;
    let watchers: Vec<(&str, &str)> = ended
        .watchers
        .iter()
        .map(|watcher| (watcher.id.as_str(), watcher.command.as_str()))
        .collect();
    let end = sandbox_ended(&watchers, ended.end);
    let text = match admit(&ended.conversation, limit, None, Instant::now()) {
        Admit::Wake => end,
        // The hour's last turn says both: with the limit alone, the agent never learnt that they ended (GW-I-835).
        Admit::Limit => format!("{end}\n\n{}", limited(limit)),
        // Ended by a person's hand, so no loop comes of it: dropped, it left the task without its watchers (GW-I-834).
        Admit::Drop if limit > 0 && ended.end.by_hand() => end,
        Admit::Drop => {
            tracing::info!(conversation_id = %ended.conversation, "a sandbox's end under its watchers wasn't told: wakes are off or at their bound");
            return;
        }
    };
    let sandbox: String = ended.sandbox.chars().take(64).collect();
    let key = format!("{ENDED_KEY}{}:{sandbox}", ended.conversation);
    enqueue(state, &ended.conversation, key, text, first.id.clone());
}

/// Sends `text` as the task's next turn, marked as `watcher`'s, under `key`, through the task's delivery worker.
fn enqueue(
    state: &Arc<State>,
    conversation: &ConversationId,
    key: String,
    text: String,
    watcher: String,
) {
    let turn = ClientFrame::UserMessage {
        text,
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: Some(Box::new(TurnOrigin::Watcher { watcher })),
        left_out: None,
    };
    let mut queues = QUEUES.lock().unwrap_or_else(PoisonError::into_inner);
    let turn = match queues.get(conversation) {
        Some(queue) => match queue.send((key, turn)) {
            Ok(()) => return,
            Err(mpsc::error::SendError(turn)) => turn,
        },
        None => (key, turn),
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

/// How far back a stored wake may still become a turn: well inside the shortest time a turn's key is kept (an hour,
/// `[limits] idempotency_hours`), so a wake whose turn was made and its key purged is never made again.
const RECOVERED_WITHIN_SECS: f64 = 1800.0;

/// At a revision 17 runtime's registration, the task's wakes stored in this sandbox in the last half hour that have no
/// turn go as woken now, in order: the gateway stores a wake before it makes its turn, so a gateway that stopped, or a
/// store that answered too late, between the two left it unsaid, and the runtime replays nothing it was told is stored
/// (review of #270, round 2). A watcher stopped after its lines leaves them unsaid, as its waiting wakes are withdrawn
/// (GW-I-423); a watcher's exit still says it ended. A wake also replayed now is sent once, by its key.
pub(crate) async fn recover(state: Arc<State>, conversation: ConversationId) {
    match unsaid(&state, &conversation).await {
        Ok(wakes) => {
            for wake in wakes {
                woke(&state, &conversation, wake);
            }
        }
        Err(error) => {
            tracing::warn!(conversation_id = %conversation, code = error.code(), "the task's stored wakes weren't checked for their turns");
        }
    }
}

/// The task's stored wakes [`recover`] sends, oldest first.
async fn unsaid(state: &State, conversation: &ConversationId) -> Result<Vec<Wake>, GatewayError> {
    let id = crate::conversations::uuid(conversation)?;
    let key = format!("watcher-wake:{conversation}:");
    let rows = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query!(
            "SELECT e.seq, e.frame AS \"frame!\" FROM events e \
             JOIN sandbox_instances s ON s.conversation_id = e.conversation_id \
             JOIN conversations c ON c.id = e.conversation_id \
             WHERE e.conversation_id = $1 AND e.frame->'event'->>'type' = 'watcher.woke' \
             AND e.ts >= s.created_at - interval '30 seconds' \
             AND e.ts >= CURRENT_TIMESTAMP - make_interval(secs => $3::double precision) \
             AND NOT EXISTS (SELECT 1 FROM idempotency i WHERE i.user_id = c.owner_id AND i.key = $2 || e.seq::text) \
             AND (jsonb_typeof(e.frame->'event'->'exit') = 'object' OR NOT EXISTS (SELECT 1 FROM events d \
                  WHERE d.conversation_id = e.conversation_id AND d.seq > e.seq \
                  AND d.frame->'event'->>'type' = 'watcher.ended' \
                  AND d.frame->'event'->>'watcher' = e.frame->'event'->>'watcher' \
                  AND d.frame->'event'->>'reason' IN ('stopped_by_agent', 'stopped_by_person'))) \
             ORDER BY e.seq",
            id,
            key,
            RECOVERED_WITHIN_SECS
        )
        .fetch_all(&state.pool)
        .await?)
    })
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(
            |row| match serde_json::from_value::<ServerFrame>(row.frame).ok()? {
                ServerFrame::Event {
                    event:
                        tqa_types::Event::WatcherWoke {
                            watcher,
                            lines,
                            left_out,
                            exit,
                        },
                    ..
                } => Some(Wake {
                    watcher,
                    lines,
                    left_out,
                    exit,
                    seq: u64::try_from(row.seq).ok()?.into(),
                }),
                _ => None,
            },
        )
        .collect())
}

/// Sends a task's wakes in order until none came for a while; it leaves the queue under the queues' lock, so a wake is
/// either in its channel or starts the next worker.
async fn work(
    state: Arc<State>,
    id: ConversationId,
    mut turns: mpsc::UnboundedReceiver<(String, ClientFrame)>,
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

/// `watcher.ended`'s reason for a watcher that ended with its sandbox, as `WatcherEndReason::SandboxEnded` is written.
const SANDBOX_ENDED: &str = "sandbox_ended";

/// A watcher running in a task's sandbox, as its journal says.
#[derive(Debug, Serialize)]
pub(crate) struct Running {
    /// Its id in the sandbox (`w1`).
    pub id: String,
    /// The command it runs.
    pub command: String,
    /// When its start was journaled, by the runtime's clock.
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: time::OffsetDateTime,
}

/// The watchers running in the task's sandbox: those whose start was journaled in this sandbox (give or take the
/// clocks, as the idle check counts) and whose end wasn't, oldest first. None without a sandbox.
///
/// # Errors
/// Storage failure.
pub(crate) async fn running(
    store: impl sqlx::PgExecutor<'_>,
    conversation: uuid::Uuid,
) -> Result<Vec<Running>, GatewayError> {
    journaled(store, conversation, false).await
}

/// The watchers [`running`] answers and, `with_sandbox`, those the runtime said ended with the sandbox too: they run no
/// more, but nobody has told the task (GW-I-641).
async fn journaled(
    store: impl sqlx::PgExecutor<'_>,
    conversation: uuid::Uuid,
    with_sandbox: bool,
) -> Result<Vec<Running>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT e.frame->'event'->>'type' AS \"kind!\", e.frame->'event'->>'watcher' AS \"watcher!\", \
         e.frame->'event'->>'command' AS command, e.frame->'event'->>'reason' AS reason, e.ts FROM events e \
         JOIN sandbox_instances s ON s.conversation_id = e.conversation_id WHERE e.conversation_id = $1 \
         AND e.ts >= s.created_at - interval '30 seconds' AND e.seq > s.watchers_after \
         AND e.frame->'event'->>'type' IN ('watcher.started', 'watcher.ended') ORDER BY e.seq",
        conversation
    )
    .fetch_all(store)
    .await?;
    let mut live: Vec<Running> = Vec::new();
    for row in rows {
        // Kept only with its start here: one told already has its start before `watchers_after`.
        if with_sandbox && row.reason.as_deref() == Some(SANDBOX_ENDED) {
            continue;
        }
        live.retain(|running| running.id != row.watcher);
        if row.kind == "watcher.started" {
            live.push(Running {
                id: row.watcher,
                command: row.command.unwrap_or_default(),
                started_at: row.ts,
            });
        }
    }
    Ok(live)
}

/// The task's sandbox ended: the watchers its journal shows running so far, or ended by the sandbox's end itself, which
/// only this tells the task (GW-I-641). None of them counts as running from here on, though the record may stay for the
/// replacement (`watchers_after`, migration 0113; review of #272). An event of that sandbox may still be on its way into
/// the journal: its append holds the task's row until its commit, so this waits for it and sees it (GW-I-541).
///
/// # Errors
/// Storage failure: nothing changed then.
pub(crate) async fn end_here(
    pool: &sqlx::PgPool,
    conversation: uuid::Uuid,
) -> Result<Vec<Running>, GatewayError> {
    let mut transaction = pool.begin().await?;
    sqlx::query_scalar!(
        "SELECT state FROM conversations WHERE id=$1 FOR SHARE",
        conversation
    )
    .fetch_optional(&mut *transaction)
    .await?;
    let ended = journaled(&mut *transaction, conversation, true).await?;
    if !ended.is_empty() {
        sqlx::query!(
            "UPDATE sandbox_instances SET watchers_after = \
             (SELECT COALESCE(max(seq), 0) FROM events WHERE conversation_id = $1) WHERE conversation_id = $1",
            conversation
        )
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(ended)
}

/// As [`watching`], on a connection or in a transaction of the caller's.
///
/// # Errors
/// Storage failure.
pub(crate) async fn runs(
    store: impl sqlx::PgExecutor<'_>,
    conversation: uuid::Uuid,
) -> Result<bool, GatewayError> {
    Ok(!running(store, conversation).await?.is_empty())
}

/// Whether the task's sandbox runs a watcher. Such a sandbox keeps its slot (ADR-0042).
///
/// # Errors
/// Storage failure.
pub(crate) async fn watching(
    pool: &sqlx::PgPool,
    conversation: uuid::Uuid,
) -> Result<bool, GatewayError> {
    runs(pool, conversation).await
}

/// `GET /api/v1/conversations/{id}/watchers`: `200 {"watchers": [{id, command, started_at}]}`, the watchers running
/// in the task's sandbox, oldest first: as its runtime says while it is linked (GW-I-634), else by the journal.
///
/// # Errors
/// `403` for another person's task, `404` for a missing one; a store failure.
pub(crate) async fn list(
    axum::extract::State(state): axum::extract::State<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
) -> Result<Json<serde_json::Value>, GatewayError> {
    crate::conversations::authorize(&state, &user, &id, false).await?;
    let conversation = crate::conversations::uuid(&id)?;
    let watchers = crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        now::listed(&state, &id, conversation),
    )
    .await?;
    Ok(Json(serde_json::json!({ "watchers": watchers })))
}

/// `POST /api/v1/conversations/{id}/watchers/stop` `{}`: `202` with no body. The task's runtime stops every watcher,
/// and each one's end arrives as its `watcher.ended` notice (reason `person`). A runtime below revision 17 has none and
/// is sent nothing; with none listed there is nothing to stop. The key is taken only once the stop reached the runtime,
/// so a stop refused for want of its link goes when asked again (review of #270, F11).
///
/// # Errors
/// `403` for another person's task, `404` for a missing one; `409 sandbox_not_ready` while watchers are listed but the
/// task's runtime can't be reached; a missing or reused `Idempotency-Key`; a store failure.
pub(crate) async fn stop(
    axum::extract::State(state): axum::extract::State<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    headers: HeaderMap,
) -> Result<Response, GatewayError> {
    crate::conversations::authorize(&state, &user, &id, false).await?;
    let keyed = Keyed::new(
        user.id,
        &headers,
        format!("POST /api/v1/conversations/{id}/watchers/stop"),
        &serde_json::json!({}),
    )?;
    let conversation = crate::conversations::uuid(&id)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        if answered(&state, &keyed).await? {
            return Ok(());
        }
        // Delivered with no connection held, so a stalled link keeps no transaction open (GW-I-427). Two stops under
        // one key at once may both reach the runtime: the second stops nothing more.
        if !now::listed(&state, &id, conversation).await?.is_empty() {
            match state.links.sandbox(&id) {
                Some((_, revision)) if revision < tqa_types::WATCHERS_REVISION => {}
                Some(_) => state
                    .links
                    .deliver(&id, ClientFrame::WatchersStop {})
                    .await
                    .map_err(|error| {
                        tracing::info!(conversation_id = %id, code = error.code(), "a person's Stop watchers didn't reach the runtime");
                        GatewayError::Conflict("sandbox_not_ready")
                    })?,
                None => return Err(GatewayError::Conflict("sandbox_not_ready")),
            }
        }
        let mut transaction = state.pool.begin().await?;
        if keyed.begin(&state, &mut transaction).await?.is_some() {
            return Ok(());
        }
        keyed
            .record(
                &mut transaction,
                StatusCode::ACCEPTED,
                &serde_json::json!({}),
            )
            .await?;
        transaction.commit().await?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::ACCEPTED.into_response())
}

/// Whether a stop was already answered under `keyed`'s key (a reused key with another request is refused). The key's
/// lock is let go at once, before anything is delivered.
async fn answered(state: &State, keyed: &Keyed<'_>) -> Result<bool, GatewayError> {
    let mut transaction = state.pool.begin().await?;
    let cached = keyed.begin(state, &mut transaction).await?.is_some();
    transaction.rollback().await?;
    Ok(cached)
}

/// Sends `turn` as the task's owner's, under its wake's key: it waits behind a run in progress as any message does, and
/// a wake sent before is not sent again.
async fn deliver(
    state: &State,
    id: &ConversationId,
    (key, turn): (String, ClientFrame),
) -> Result<(), GatewayError> {
    let owner = sqlx::query_scalar!(
        "SELECT owner_id FROM conversations WHERE id = $1",
        crate::conversations::uuid(id)?
    )
    .fetch_one(&state.pool)
    .await?;
    let user = crate::teams::first_turn::person(state, owner).await?;
    crate::actions::send_turn(state, &user, id, (&key, turn), None).await?;
    Ok(())
}

#[cfg(test)]
#[path = "watchers/tests.rs"]
mod tests;
