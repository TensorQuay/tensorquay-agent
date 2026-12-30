//! Tasks message each other (ADR-0042 sections 9 to 11). A run lists its person's own tasks and sends one of them a
//! message by id, which becomes that task's next turn as a person's message does, marked with the sender's id, title
//! and hop and framed by the gateway as another agent's message, never the person's instruction. Never another
//! person's task, a deleted one or an agent team's helper: each is "no such task of yours", alike.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    Json,
    body::Bytes,
    extract::{ConnectInfo, Path, Query, State as AppState},
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::Value;
use tqa_types::{
    ClientFrame, ConversationId, MAX_LISTED_TASKS, MAX_TASK_ATTACHMENTS, MAX_TASK_HOPS,
    MAX_USER_MESSAGE_BYTES, TaskList, TaskMessage, TaskMessageSent, TaskRef, TaskSummary,
    TurnOrigin,
};
use uuid::Uuid;

use crate::{GatewayError, app::State, conversations::idempotent::Keyed};

mod sentence;
pub(crate) use sentence::{ids_from, outside};

/// The longest attachment path, as a workspace path may be.
const MAX_PATH_BYTES: usize = 1024;
/// A task message's request body is bounded: the text and the paths of its attachments.
const MAX_REQUEST_BYTES: usize = MAX_USER_MESSAGE_BYTES + 64 * 1024;

/// `GET /runtime/tasks`'s query.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListQuery {
    /// Only tasks whose title contains this, case ignored.
    title: Option<String>,
}

/// A task as the sender sees it.
struct Task {
    owner: Uuid,
    title: String,
}

/// `GET /runtime/tasks`: `200` [`TaskList`], the calling task's person's own tasks, the most recently active first,
/// at most [`MAX_LISTED_TASKS`]; never another person's, a deleted one or an agent team's helper.
///
/// # Errors
/// `401` without a live runtime token; `403 team_helper` for a helper's call; `403 tool_not_allowed` when the task's profile
/// has a list of tools without `list_tasks`; `400` for an unknown query parameter or a title past 100 characters; a store
/// failure.
pub(crate) async fn list(
    AppState(state): AppState<Arc<State>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<TaskList>, GatewayError> {
    let caller = crate::teams::runtime::conversation(&state, &headers, peer).await?;
    refuse_helper(&state, caller).await?;
    refuse_unlisted(&state, caller, "list_tasks").await?;
    let title = crate::search::text(query.title.as_deref())?;
    let pattern = crate::search::literal(&title);
    let limit = i64::try_from(MAX_LISTED_TASKS).map_err(|_| GatewayError::Io)?;
    let rows = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!(
            "SELECT c.id, c.title, c.template, c.last_activity_at FROM conversations c \
             JOIN conversations me ON me.id = $1 \
             WHERE c.owner_id = me.owner_id AND c.state <> 'deleted' \
             AND NOT EXISTS (SELECT 1 FROM agent_team_members m WHERE m.conversation_id = c.id) \
             AND ($2 = '' OR c.title ILIKE '%' || $2 || '%') \
             ORDER BY c.last_activity_at DESC, c.id DESC LIMIT $3",
            caller,
            pattern,
            limit
        )
        .fetch_all(&state.pool)
        .await
        .map_err(GatewayError::from)
    })
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let statuses = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        crate::conversations::latest_statuses(&state.pool, &ids)
            .await
            .map_err(GatewayError::from)
    })
    .await?;
    let tasks = rows
        .into_iter()
        .map(|row| {
            Ok(TaskSummary {
                id: conversation_id(row.id)?,
                title: row.title,
                environment: row.template,
                running: statuses.get(&row.id) == Some(&crate::channels::store::RunStatus::Running),
                last_active_at: row
                    .last_activity_at
                    .format(&time::format_description::well_known::Rfc3339)
                    .map_err(|_| GatewayError::Io)?,
                this_task: row.id == caller,
            })
        })
        .collect::<Result<Vec<_>, GatewayError>>()?;
    Ok(Json(TaskList { tasks }))
}

/// `POST /runtime/tasks/{id}/messages` [`TaskMessage`]: `200` [`TaskMessageSent`]. The message becomes the target's
/// next turn, as its person's would (it waits behind a run in progress). The `Idempotency-Key` is required: a retried
/// call answers as the first did and sends nothing more.
///
/// # Errors
/// `401`; `403 team_helper` for a helper's call, `403 tool_not_allowed` when the task's profile has a list of tools without
/// `send_to_task`, `403 task_messages_off` when `[tasks] task_messages_per_hour` is 0;
/// `404` for an id that is unknown, deleted, another person's or a helper's, alike; `409 own_task` for the sender
/// itself; `409 hop_limit` past [`MAX_TASK_HOPS`] agent-to-agent messages in a row; `429 task_messages_limit` past the
/// hourly bound; `400` naming the field; `413`; a missing or reused `Idempotency-Key`; the target's message refusals;
/// a store failure.
pub(crate) async fn send(
    AppState(state): AppState<Arc<State>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(target): Path<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Result<Json<Value>, GatewayError> {
    let sender = crate::teams::runtime::conversation(&state, &headers, peer).await?;
    refuse_helper(&state, sender).await?;
    refuse_unlisted(&state, sender, "send_to_task").await?;
    let per_hour = state.config.tasks.task_messages_per_hour;
    if per_hour == 0 {
        return Err(GatewayError::Denied("task_messages_off"));
    }
    let request = message(&bytes)?;
    // Any id that isn't a task of the sender's person is the same 404, a malformed one too.
    let target = Uuid::parse_str(&target).map_err(|_| GatewayError::NotFound)?;
    let route = format!("POST /runtime/tasks/{target}/messages as {sender}");
    let me = task(&state, sender)
        .await?
        .ok_or(GatewayError::Unauthorized)?;
    let keyed = Keyed::for_conversation(me.owner, sender, &headers, route, &request)?;
    if let Some(body) = answered(&state, &keyed).await? {
        return Ok(Json(body));
    }
    let answering = answering(&state, sender).await?;
    let hop = answering.as_ref().map_or(0, |turn| turn.hop);
    let (to, hop) = match admit(&state, (sender, &me), (target, hop), per_hour).await {
        Err(error) => {
            if let Some(refused) = Refused::by(&error) {
                tell_who_asked(&state, (sender, &me), (target, refused), answering).await;
            }
            return Err(error);
        }
        admitted => admitted?,
    };
    let to_id = conversation_id(target)?;
    let person = crate::teams::first_turn::person(&state, me.owner).await?;
    // The turn's own key comes from the call's, so a call retried after its turn was stored stores it once. A turn
    // stored already is the first try's, its files placed: placing them again would put copies beside it and give a
    // turn the stored one doesn't match (review of #270, F7).
    let key = format!("{MESSAGE}{}", keyed.key());
    if !stored(&state, person.id, &key).await? {
        let text = sentence::from_task(&me.title, &conversation_id(sender)?, &request.text);
        if text.len() > MAX_USER_MESSAGE_BYTES {
            return Err(GatewayError::BodyTooLarge);
        }
        // Before any file is placed: the person may have lost the target's workspace (GW-I-461), or the target can't take
        // a message now (GW-I-632).
        crate::actions::would_take(&state, &to_id).await?;
        let attachments = carry(&state, (sender, target), &request.attachments).await?;
        let turn = turn(&me, sender, text, attachments, hop)?;
        crate::actions::send_message(&state, &person, &to_id, (&key, turn)).await?;
    }
    let body = serde_json::to_value(TaskMessageSent {
        task: TaskRef {
            id: to_id,
            title: to.title,
        },
    })?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        if let Some((_, answered)) = keyed.begin(&state, &mut transaction).await? {
            return Ok(Json(answered));
        }
        keyed
            .record(&mut transaction, StatusCode::OK, &body)
            .await?;
        transaction.commit().await?;
        Ok(Json(body))
    })
    .await
}

/// The request body, within its bounds.
///
/// # Errors
/// `413` past the body's or the text's bound; `400` naming the field.
fn message(bytes: &[u8]) -> Result<TaskMessage, GatewayError> {
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(GatewayError::BodyTooLarge);
    }
    let request: TaskMessage = crate::teams::runtime::decode(bytes)?;
    if request.text.trim().is_empty() {
        return Err(GatewayError::Invalid {
            field: "text",
            reason: crate::error::InvalidReason::ValueEmpty,
        });
    }
    if request.text.len() > MAX_USER_MESSAGE_BYTES {
        return Err(GatewayError::BodyTooLarge);
    }
    attachment_paths(&request.attachments)?;
    Ok(request)
}

/// At most [`MAX_TASK_ATTACHMENTS`] workspace paths, each relative and staying inside the workspace.
///
/// # Errors
/// `400` on `attachments`.
fn attachment_paths(paths: &[String]) -> Result<(), GatewayError> {
    use crate::error::InvalidReason;
    if paths.len() > MAX_TASK_ATTACHMENTS {
        return Err(GatewayError::Invalid {
            field: "attachments",
            reason: InvalidReason::ValueTooLong,
        });
    }
    let escapes = |path: &str| {
        path.is_empty()
            || path.len() > MAX_PATH_BYTES
            || path.starts_with('/')
            || path.contains('\0')
            || path.split('/').any(|part| part.is_empty() || part == "..")
    };
    if paths.iter().any(|path| escapes(path)) {
        return Err(GatewayError::Invalid {
            field: "attachments",
            reason: InvalidReason::ParameterInvalid,
        });
    }
    Ok(())
}

/// The sender's files, read from its workspace into the gateway's store and then placed in the target's `uploads/` as
/// a person's attachments, in order; their workspace paths there. Every file is read, and checked against the per-file
/// limit and the upload space, before any is placed, so a missing or too large one refuses the whole send.
///
/// # Errors
/// Per file, naming it: `400 path_invalid`, `404`, `413 upload_too_large`, `409 uploads_full`, `409 file_changed`,
/// `409 files_unavailable`; storage failures.
async fn carry(
    state: &Arc<State>,
    (sender, target): (Uuid, Uuid),
    paths: &[String],
) -> Result<Vec<String>, GatewayError> {
    use crate::files::handed;
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let from = handed::workspace(state, sender).await?;
    let staging = state.storage.handed_staging(sender).await?;
    let carried = async {
        let limits = handed::limits(state);
        let mut total: u64 = 0;
        for (index, path) in paths.iter().enumerate() {
            let (size, _) = handed::copy_out(
                state,
                &from,
                path,
                &staging.join(index.to_string()),
                limits.per_file,
            )
            .await
            .map_err(|error| error.for_file_up_to(path, limits.per_file))?;
            total = total.saturating_add(size);
            if total > limits.per_workspace {
                return Err(GatewayError::Conflict("uploads_full").for_file(path));
            }
        }
        let mut placed = Vec::with_capacity(paths.len());
        for (index, path) in paths.iter().enumerate() {
            let name = path.rsplit('/').next().unwrap_or(path);
            let stored = staging.join(index.to_string());
            placed.push(
                handed::place_in_task(state, target, name, &stored)
                    .await
                    .map_err(|error| error.for_file_up_to(path, limits.per_file))?,
            );
        }
        Ok(placed)
    }
    .await;
    if let Err(error) = state.storage.remove_handed(&staging).await {
        tracing::warn!(
            code = error.code(),
            "a task message's file copies weren't removed"
        );
    }
    carried
}

/// Whether `sender`, whose run answers a turn at hop `answered`, may send `target` a message now: the target task, and
/// the hop the message carries.
///
/// # Errors
/// `404` for a target that isn't a task of the sender's person; `409 own_task`; `409 hop_limit`; `429
/// task_messages_limit`; a store failure.
async fn admit(
    state: &State,
    (sender, me): (Uuid, &Task),
    (target, answered): (Uuid, u16),
    per_hour: u32,
) -> Result<(Task, u16), GatewayError> {
    let to = task(state, target)
        .await?
        .filter(|to| to.owner == me.owner)
        .ok_or(GatewayError::NotFound)?;
    if target == sender {
        return Err(GatewayError::Conflict("own_task"));
    }
    let hop = answered.saturating_add(1);
    if hop > MAX_TASK_HOPS {
        return Err(GatewayError::Conflict("hop_limit"));
    }
    within_hour(state, (me.owner, sender), per_hour).await?;
    Ok((to, hop))
}

/// The key prefix of another task's message.
const MESSAGE: &str = "task-message:";

/// The key prefix of a notice that a task message wasn't delivered: such a notice, withdrawn in turn, is never said
/// back again, so two tasks the gateway can't reach never pass notices to and fro.
const UNDELIVERED: &str = "task-undelivered:";

/// Whether `key` is a notice's that a task message wasn't delivered.
pub(crate) fn is_undelivered(key: &str) -> bool {
    key.starts_with(UNDELIVERED)
}

/// Something no runtime tells a sender: it is told in a turn from the task it asked.
#[derive(Debug)]
pub(crate) enum Untold {
    /// Its message never reached the task.
    Message(Undelivered),
    /// The gateway ended a run of this task itself, which may have had a question to answer.
    RunEnded(ConversationId),
}

/// Why a task message never reached its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Its target's runtime can't read it.
    TooOld,
    /// Its target's environment was given up on.
    NotStarted,
    /// A person cancelled it while it waited.
    Cancelled,
}

/// A task message that ended before its target read it, for its sender to be told.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Undelivered {
    /// The withdrawn turn's key; the notice's key comes from it, so the notice is stored once.
    pub key: String,
    /// The person both tasks belong to.
    pub person: Uuid,
    pub sender: ConversationId,
    pub target: ConversationId,
    /// The withdrawn message's hop: the notice goes as the next, so the hop limit bounds what follows.
    pub hop: u16,
    /// The withdrawn turn's text, as the target would have read it.
    pub text: String,
    pub why: Why,
}

/// Tells a withdrawn message's sender, in the background: whoever withdrew it doesn't wait for that.
pub(crate) fn withdrawn(state: &Arc<State>, message: Undelivered) {
    let owned = state.clone();
    state
        .tasks
        .spawn(async move { say(&owned, Untold::Message(message)).await });
}

/// Tells each withdrawn task message's sender, in a turn from its target, until the gateway stops.
pub(crate) async fn tell_undelivered(
    state: Arc<State>,
    mut queue: tokio::sync::mpsc::UnboundedReceiver<Untold>,
) {
    loop {
        let next = tokio::select! {
            () = state.cancel.cancelled() => return,
            next = queue.recv() => next,
        };
        let Some(untold) = next else { return };
        say(&state, untold).await;
    }
}

async fn say(state: &Arc<State>, untold: Untold) {
    match untold {
        Untold::Message(undelivered) => {
            if let Err(error) = tell(state, &undelivered).await {
                tracing::warn!(conversation_id = %undelivered.sender, code = error.code(),
                    "an undelivered task message's sender wasn't told");
            }
        }
        Untold::RunEnded(task) => run_ended(Arc::clone(state), task, None).await,
    }
}

/// How far back a run's end is still told: well inside the shortest time a turn's key is kept (an hour, `[limits]
/// idempotency_hours`), so an end whose notice was sent and its key purged is never told again.
const TOLD_WITHIN_SECS: f64 = 1800.0;

/// `task`'s run that `ended` at that place, else its last one, failed or was stopped: whoever asked what it was answering is
/// told that no answer comes, unless the answer went (GW-I-682). Asked at the run's end, and again at the runtime's next
/// registration, for a gateway that stopped between the two; the notice's key has it told once.
pub(crate) async fn run_ended(state: Arc<State>, task: ConversationId, ended: Option<i64>) {
    if let Err(error) = tell_run_ended(&state, &task, ended).await {
        tracing::warn!(conversation_id = %task, code = error.code(),
            "a task wasn't told that the run with its question ended");
    }
}

async fn tell_run_ended(
    state: &Arc<State>,
    id: &ConversationId,
    ended: Option<i64>,
) -> Result<(), GatewayError> {
    let answering = Uuid::parse_str(id.as_str()).map_err(|_| GatewayError::Io)?;
    let turn = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        crate::events::cut_short(
            &mut connection,
            &state.storage,
            answering,
            (ended, TOLD_WITHIN_SECS),
        )
        .await
    })
    .await?;
    let Some(turn) = turn.filter(|turn| sentence::is_message(&turn.text)) else {
        return Ok(());
    };
    let Some(TurnOrigin::Task {
        task: from, hop, ..
    }) = turn.origin.map(|origin| *origin)
    else {
        return Ok(());
    };
    let Some(me) = task(state, answering).await? else {
        return Ok(());
    };
    if sent_since(state, id, (&from, turn.at)).await? {
        return Ok(());
    }
    let question = Answering {
        from,
        seq: turn.seq,
        hop,
        text: turn.text,
    };
    let why = if turn.failed {
        sentence::NoAnswer::RunFailed
    } else {
        sentence::NoAnswer::RunStopped
    };
    no_answer(state, (answering, &me), &question, why).await
}

/// Whether `asker` has a message of `sender`'s stored `since` it asked: its answer. The turn itself is looked for, never the
/// call that sent it, which is recorded only after the turn: a run that ended between the two would have the asker told
/// both the answer and that none comes.
async fn sent_since(
    state: &State,
    sender: &ConversationId,
    (asker, since): (&ConversationId, time::OffsetDateTime),
) -> Result<bool, GatewayError> {
    let asker = Uuid::parse_str(asker.as_str()).map_err(|_| GatewayError::Io)?;
    let turns = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT queued_frame FROM idempotency WHERE conversation_id = $1 AND created_at >= $2 \
             AND starts_with(key, $3)",
            asker,
            since,
            MESSAGE
        )
        .fetch_all(&state.pool)
        .await?)
    })
    .await?;
    Ok(turns.iter().flatten().any(|frame| {
        matches!(
            ClientFrame::parse(frame),
            Ok(ClientFrame::UserMessage { origin: Some(origin), .. })
                if matches!(origin.as_ref(), TurnOrigin::Task { task, .. } if task == sender)
        )
    }))
}

/// Stores the notice as the sender's next turn, from the target, the hop after the message's. A sender or target
/// deleted since is told nothing.
async fn tell(state: &Arc<State>, undelivered: &Undelivered) -> Result<(), GatewayError> {
    let target = Uuid::parse_str(undelivered.target.as_str()).map_err(|_| GatewayError::Io)?;
    let Some(to) = task(state, target).await? else {
        return Ok(());
    };
    let person = crate::teams::first_turn::person(state, undelivered.person).await?;
    let message = sentence::message_of(&undelivered.text);
    let no_answer = |why| sentence::unanswered(&to.title, &undelivered.target, (why, message));
    let text = match undelivered.why {
        Why::TooOld => sentence::undelivered(&to.title, &undelivered.target, message),
        Why::NotStarted => no_answer(sentence::NoAnswer::NotStarted),
        Why::Cancelled => no_answer(sentence::NoAnswer::Cancelled),
    };
    let turn = ClientFrame::UserMessage {
        text,
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: Some(Box::new(TurnOrigin::Task {
            task: undelivered.target.clone(),
            title: to.title,
            hop: undelivered.hop.saturating_add(1),
        })),
        left_out: None,
    };
    let key = format!("{UNDELIVERED}{}", undelivered.key);
    match crate::actions::send_turn(state, &person, &undelivered.sender, (&key, turn), None).await {
        Ok(_) | Err(GatewayError::NotFound | GatewayError::Conflict("conversation_deleted")) => {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Whether the person's turn under `key` is stored already: a call retried after its turn was stored.
async fn stored(state: &State, person: Uuid, key: &str) -> Result<bool, GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM idempotency WHERE key = $1 AND user_id = $2) AS \"stored!\"",
            key,
            person
        )
        .fetch_one(&state.pool)
        .await
        .map_err(GatewayError::from)
    })
    .await
}

/// The target's turn: `text`, the message framed as another agent's, with its files' paths there and where it came from.
///
/// # Errors
/// The sender's id as a conversation id.
fn turn(
    me: &Task,
    sender: Uuid,
    text: String,
    attachments: Vec<String>,
    hop: u16,
) -> Result<ClientFrame, GatewayError> {
    let from = conversation_id(sender)?;
    Ok(ClientFrame::UserMessage {
        text,
        attachments,
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: Some(Box::new(TurnOrigin::Task {
            task: from,
            title: me.title.clone(),
            hop,
        })),
        left_out: None,
    })
}

/// The answer a call under the same key already had, if any.
async fn answered(state: &State, keyed: &Keyed<'_>) -> Result<Option<Value>, GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        let answered = keyed.begin(state, &mut transaction).await?;
        transaction.commit().await?;
        Ok(answered.map(|(_, body)| body))
    })
    .await
}

/// `403 team_helper` for an agent team's helper: it works for its lead, who hands its work on.
async fn refuse_helper(state: &State, conversation: Uuid) -> Result<(), GatewayError> {
    let helper = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM agent_team_members WHERE conversation_id = $1) AS \"helper!\"",
            conversation
        )
        .fetch_one(&state.pool)
        .await
        .map_err(GatewayError::from)
    })
    .await?;
    if helper {
        Err(GatewayError::Denied("team_helper"))
    } else {
        Ok(())
    }
}

/// `403 tool_not_allowed` unless the task's profile lets its runs have `tool`: its own copy, as it is at this call.
async fn refuse_unlisted(
    state: &State,
    conversation: Uuid,
    tool: &str,
) -> Result<(), GatewayError> {
    let copy = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query_scalar!(
            "SELECT profile FROM conversations WHERE id = $1",
            conversation
        )
        .fetch_optional(&state.pool)
        .await
        .map_err(GatewayError::from)
    })
    .await?
    .ok_or(GatewayError::Unauthorized)?;
    if crate::profiles::allows(copy, tool)? {
        Ok(())
    } else {
        Err(GatewayError::Denied("tool_not_allowed"))
    }
}

/// `429 task_messages_limit` once the sender has sent `per_hour` task messages in the last hour, with the seconds
/// until the oldest of them ages out. The sends are the calls answered under a key, so a retry is never counted again.
async fn within_hour(
    state: &State,
    (owner, sender): (Uuid, Uuid),
    per_hour: u32,
) -> Result<(), GatewayError> {
    let route = format!("POST /runtime/tasks/%/messages as {sender}");
    let row = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!(
            "SELECT count(*) AS \"sent!\", \
             COALESCE(EXTRACT(EPOCH FROM min(created_at) + interval '1 hour' - CURRENT_TIMESTAMP), 0)::float8 \
             AS \"wait!\" FROM idempotency WHERE user_id = $1 AND about_conversation = $2 AND route LIKE $3 \
             AND created_at > CURRENT_TIMESTAMP - interval '1 hour'",
            owner,
            sender,
            route
        )
        .fetch_one(&state.pool)
        .await
        .map_err(GatewayError::from)
    })
    .await?;
    if row.sent < i64::from(per_hour) {
        return Ok(());
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1..=3600 first"
    )]
    let wait = row.wait.ceil().clamp(1.0, 3600.0) as u64;
    Err(GatewayError::TaskMessageRate(wait))
}

/// A task that is there and no agent team's helper: its person and title.
async fn task(state: &State, id: Uuid) -> Result<Option<Task>, GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let row = sqlx::query!(
            "SELECT c.owner_id, c.title FROM conversations c WHERE c.id = $1 AND c.state <> 'deleted' \
             AND NOT EXISTS (SELECT 1 FROM agent_team_members m WHERE m.conversation_id = c.id)",
            id
        )
        .fetch_optional(&state.pool)
        .await?;
        Ok(row.map(|row| Task {
            owner: row.owner_id,
            title: row.title,
        }))
    })
    .await
}

/// The task message that a run is answering.
struct Answering {
    /// The task that sent it.
    from: ConversationId,
    /// Its place in the answering task's journal, which it shares with no other turn.
    seq: i64,
    hop: u16,
    text: String,
}

/// The task message the sender's run is answering; none for a person's message, a watcher's wake or any other turn.
async fn answering(state: &State, sender: Uuid) -> Result<Option<Answering>, GatewayError> {
    let turn = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!(
            "SELECT e.seq, e.frame->'event'->'origin' AS origin, e.frame->'event'->>'text' AS text \
             FROM events e WHERE e.conversation_id = $1 \
             AND e.frame->'event'->>'type' = 'message.user' ORDER BY e.seq DESC LIMIT 1",
            sender
        )
        .fetch_optional(&state.pool)
        .await
        .map_err(GatewayError::from)
    })
    .await?;
    let Some(turn) = turn else { return Ok(None) };
    let origin = turn
        .origin
        .and_then(|origin| serde_json::from_value::<TurnOrigin>(origin).ok());
    Ok(match origin {
        Some(TurnOrigin::Task { task, hop, .. }) => Some(Answering {
            from: task,
            seq: turn.seq,
            hop,
            text: turn.text.unwrap_or_default(),
        }),
        _ => None,
    })
}

/// Why the gateway refused a task's message that could have gone at another time.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Refused {
    /// Past [`MAX_TASK_HOPS`] agent-to-agent messages in a row.
    InARow,
    /// Past `[tasks] task_messages_per_hour`, for this many more seconds.
    ThisHour(u64),
}

impl Refused {
    fn by(error: &GatewayError) -> Option<Self> {
        match error {
            GatewayError::Conflict("hop_limit") => Some(Self::InARow),
            GatewayError::TaskMessageRate(wait) => Some(Self::ThisHour(*wait)),
            _ => None,
        }
    }
}

/// Tells `target` that no answer comes, if what was refused is `sender`'s answer to it (GW-I-471): its agent ended its
/// turn to wait, as `send_to_task` says, and nobody else would tell it or the person. Once per question; never for a
/// notice, so two tasks don't pass notices to and fro. The refusal stands whether or not this succeeds.
async fn tell_who_asked(
    state: &Arc<State>,
    (sender, me): (Uuid, &Task),
    (target, refused): (Uuid, Refused),
    answering: Option<Answering>,
) {
    let Some(question) = answering.filter(|turn| {
        Uuid::parse_str(turn.from.as_str()).is_ok_and(|from| from == target)
            && sentence::is_message(&turn.text)
    }) else {
        return;
    };
    let why = sentence::NoAnswer::Refused(refused);
    if let Err(error) = no_answer(state, (sender, me), &question, why).await {
        tracing::warn!(conversation_id = %question.from, code = error.code(),
            "a task wasn't told that its question gets no answer");
    }
}

/// Stores the word that `question` gets no answer as its asker's next turn, from the task that had it: once, whatever
/// said so first. An asker deleted since is told nothing.
async fn no_answer(
    state: &Arc<State>,
    (sender, me): (Uuid, &Task),
    question: &Answering,
    why: sentence::NoAnswer,
) -> Result<(), GatewayError> {
    let key = format!("{UNDELIVERED}answer:{sender}:{}", question.seq);
    let person = crate::teams::first_turn::person(state, me.owner).await?;
    if stored(state, person.id, &key).await? {
        return Ok(());
    }
    let from = conversation_id(sender)?;
    let turn = ClientFrame::UserMessage {
        text: sentence::unanswered(
            &me.title,
            &from,
            (why, sentence::message_of(&question.text)),
        ),
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: Some(Box::new(TurnOrigin::Task {
            task: from,
            title: me.title.clone(),
            hop: question.hop.saturating_add(1),
        })),
        left_out: None,
    };
    match crate::actions::send_turn(state, &person, &question.from, (&key, turn), None).await {
        Ok(_) | Err(GatewayError::NotFound | GatewayError::Conflict("conversation_deleted")) => {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn conversation_id(id: Uuid) -> Result<ConversationId, GatewayError> {
    id.to_string().parse().map_err(|_| GatewayError::Io)
}
