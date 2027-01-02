//! "Send after this" (GW-I-129..131): a message sent while the task's run is in progress waits on the gateway, as a
//! queued action marked `held`, and goes out when the run ends. Every message held meanwhile goes out as one user
//! turn, in order, the way people add "also…" follow-ups. A run that fails or is stopped drops them, but never a
//! watcher's report or another task's message (ADR-0042 section 7); after a run whose content the model's server refused, a
//! watcher's reports wait (`watchers::waiting`). Their author or
//! the task's owner may cancel one before it goes out. Clients learn of every change through an unsequenced
//! `message.queue` frame; the list endpoint is the durable view.
use crate::{
    GatewayError,
    app::State,
    auth::{Authz, User},
    conversations,
};
use axum::{
    Json,
    extract::{Path, State as AppState},
    http::StatusCode,
};
use serde::Serialize;
use std::sync::Arc;
use tqa_types::{
    ClientFrame, ConversationId, MAX_ATTACHMENTS, MAX_USER_MESSAGE_BYTES, ServerFrame,
};

/// What a turn's texts are joined with.
const SEPARATOR: &str = "\n\n";
/// The most messages the list shows.
const MAX_LISTED: i64 = 200;

/// The route a conversation's messages are recorded under (their idempotency rows).
pub(crate) fn route(id: &ConversationId) -> String {
    format!("/api/v1/conversations/{id}/messages")
}

/// The route a run's Send now is recorded under: while its row exists, the run's end keeps the messages waiting behind
/// it, which a stopped or failed run otherwise drops (GW-I-130).
pub(crate) fn send_now_route(id: &ConversationId, run: &str) -> String {
    format!("/api/v1/conversations/{id}/runs/{run}/send-now")
}

/// The route a run's Stop is recorded under.
pub(crate) fn stop_route(id: &ConversationId, run: &str) -> String {
    format!("/api/v1/conversations/{id}/runs/{run}/cancel")
}

/// The routes of everything a person stops a run with.
pub(crate) fn stop_routes(id: &ConversationId, run: &str) -> Vec<String> {
    vec![stop_route(id, run), send_now_route(id, run)]
}

/// One held message's part of a turn.
#[derive(Clone)]
pub(crate) struct Part {
    pub text: String,
    pub attachments: Vec<String>,
    /// An agent team member's first turn (revision 12): it goes as a turn of its own, never joined with another.
    pub lead_brief: Option<tqa_types::LeadBrief>,
    /// The gateway's wake of a team reader (revision 13): it too goes as a turn of its own, so its marker never covers
    /// a person's words.
    pub team_wake: Option<tqa_types::TeamWake>,
    /// The gateway's wake of a channel member (revision 16): a turn of its own too.
    pub channel_wake: Option<Box<tqa_types::ChannelWake>>,
    /// A watcher's wake or another task's message (revision 17, ADR-0042): a turn of its own, so the data it frames is
    /// never joined with a person's words.
    pub origin: Option<Box<tqa_types::TurnOrigin>>,
}

impl Part {
    /// Whether this part is a turn of its own: a brief, a wake or another task's message, all that no person typed.
    pub(crate) const fn alone(&self) -> bool {
        self.lead_brief.is_some()
            || self.team_wake.is_some()
            || self.channel_wake.is_some()
            || self.origin.is_some()
    }
}

/// The first `parts` that fit one user turn, and the turn: texts joined in order with a blank line, attachments in
/// order, each once. The first always fits (each message was within the bounds on its own); the rest wait for the
/// next turn. A member's first turn, with its lead's brief, and the gateway's wake always go alone.
pub(crate) fn join(parts: &[Part]) -> (usize, ClientFrame) {
    if let Some(first) = parts.first().filter(|part| part.alone()) {
        let (taken, text) = same_watcher(parts);
        return (
            taken,
            ClientFrame::UserMessage {
                lead_brief: first.lead_brief.clone(),
                team_wake: first.team_wake,
                channel_wake: first.channel_wake.clone(),
                origin: first.origin.clone(),
                text,
                attachments: first.attachments.clone(),
                host_keys: Vec::new(),
                left_out: None,
            },
        );
    }
    let mut text = String::new();
    let mut attachments: Vec<String> = Vec::new();
    let mut taken = 0;
    for part in parts.iter().take_while(|part| !part.alone()) {
        let joined_len = if taken == 0 {
            part.text.len()
        } else {
            text.len() + SEPARATOR.len() + part.text.len()
        };
        let mut added: Vec<&String> = Vec::new();
        for attachment in &part.attachments {
            if !attachments.contains(attachment) && !added.contains(&attachment) {
                added.push(attachment);
            }
        }
        if taken > 0
            && (joined_len > MAX_USER_MESSAGE_BYTES
                || attachments.len() + added.len() > MAX_ATTACHMENTS)
        {
            break;
        }
        if taken > 0 {
            text.push_str(SEPARATOR);
        }
        text.push_str(&part.text);
        attachments.extend(added.into_iter().cloned());
        taken += 1;
    }
    (
        taken,
        ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text,
            attachments,
            host_keys: Vec::new(),
            left_out: None,
        },
    )
}

/// The leading parts that go as the first one's turn, and their text: a watcher's wakes waiting together go as one
/// turn, each block with its own framing, within one turn's bound (GW-U-250); any other part that goes alone, alone.
fn same_watcher(parts: &[Part]) -> (usize, String) {
    let watcher = |part: &Part| match part.origin.as_deref() {
        Some(tqa_types::TurnOrigin::Watcher { watcher })
            if part.lead_brief.is_none()
                && part.team_wake.is_none()
                && part.channel_wake.is_none()
                && part.attachments.is_empty() =>
        {
            Some(watcher.clone())
        }
        _ => None,
    };
    let Some(first) = parts.first() else {
        return (0, String::new());
    };
    let mut text = first.text.clone();
    let Some(own) = watcher(first) else {
        return (1, text);
    };
    let mut taken = 1;
    for part in &parts[1..] {
        if watcher(part).as_ref() != Some(&own)
            || text.len() + SEPARATOR.len() + part.text.len() > MAX_USER_MESSAGE_BYTES
        {
            break;
        }
        text.push_str(SEPARATOR);
        text.push_str(&part.text);
        taken += 1;
    }
    (taken, text)
}

/// Why a message was refused whose task only a newer runtime may go on with (GW-I-582).
pub(crate) const RUNTIME_TOO_OLD: &str = "runtime_too_old";

/// Whether a failed action's error says its environment never started for it (GW-I-322), or only one too old for what the
/// person left out (GW-I-582): the message is then listed
/// as dropped with that reason, held or not, so a page that reloads still shows "Not sent, because the environment
/// couldn't start" with Send again, and a client that polls the list can send it again.
pub(crate) fn start_failed(error: Option<&str>) -> bool {
    error.is_some_and(|error| START_FAILED.contains(&error))
}

/// The cause stored with a turn that isn't tried again by itself: it reached a runtime and was given up
/// (`manager::settle`), or its person lost the right to run it. No page shows it: read, it is no known cause of a start.
pub(crate) const GIVEN_UP: &str = "given_up";

/// The errors that [`start_failed`] knows.
pub(crate) const START_FAILED: [&str; 4] = [
    "sandbox_failed",
    "runtime_start_failed",
    "decision_engine_unavailable",
    RUNTIME_TOO_OLD,
];

/// What is known beside a dropped message's stored reason, where its environment didn't start.
fn cause(
    stored: Option<&str>,
    known: Option<tqa_types::StartCause>,
) -> Option<tqa_types::StartCause> {
    use tqa_types::ErrorCode;
    let code = match stored? {
        "sandbox_failed" => ErrorCode::SandboxFailed,
        "runtime_start_failed" => ErrorCode::RuntimeStartFailed,
        _ => return None,
    };
    crate::manager::start_failures::cause(code, known)
}

/// Tells the task's open streams which messages wait and which were dropped (held behind a run that failed or was
/// stopped, or whose environment never started); `sent` names a turn that just went out.
///
/// # Errors
/// A store failure, or a stream that can't take the notice.
pub(crate) async fn publish(
    pool: &sqlx::PgPool,
    events: &crate::events::EventStore,
    id: &ConversationId,
    sent: Option<Vec<String>>,
) -> Result<(), GatewayError> {
    let conversation = conversations::uuid(id)?;
    let rows = sqlx::query!(
        "SELECT ordinal AS \"ordinal!\", execution_status='queued' OR execution_error IS NULL AS \"waits!\" FROM idempotency WHERE conversation_id=$1 AND route=$2 \
         AND ((held AND (execution_status='queued' OR (execution_status='failed' AND (execution_error IS NULL OR execution_error IN ('run_failed','run_cancelled'))))) \
              OR (execution_status='failed' AND execution_error NOT IN ('run_failed','run_cancelled'))) \
         ORDER BY ordinal LIMIT $3",
        conversation,
        route(id),
        MAX_LISTED
    )
    .fetch_all(pool)
    .await?;
    let (mut held, mut dropped) = (Vec::new(), Vec::new());
    for row in rows {
        if row.waits {
            held.push(row.ordinal.to_string());
        } else {
            dropped.push(row.ordinal.to_string());
        }
    }
    events.control(
        id,
        ServerFrame::MessageQueue {
            held,
            dropped,
            sent,
        },
    )
}

#[derive(Serialize)]
pub(crate) struct Author {
    id: uuid::Uuid,
    email: String,
}

/// Why a message wasn't sent, or what it waits for.
#[derive(Serialize)]
#[serde(untagged)]
enum Cause {
    Start(tqa_types::StartCause),
    /// It waits for room in its full workspace (GW-I-691).
    Room(&'static str),
}

#[derive(Serialize)]
pub(crate) struct Item {
    id: String,
    text: String,
    attachments: Vec<String>,
    author: Author,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// Why its environment didn't start, beside the reason, when that is known (GW-I-636, GW-I-643). A field of its own: an older page
    /// refuses the whole list at a reason it doesn't know.
    #[serde(skip_serializing_if = "Option::is_none")]
    cause: Option<Cause>,
    #[serde(
        with = "time::serde::rfc3339::option",
        skip_serializing_if = "Option::is_none"
    )]
    sent_at: Option<time::OffsetDateTime>,
    /// `false` on a sent message no run has taken yet; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    taken: Option<bool>,
    /// The gateway's wake of a team reader (GW-I-298): a client shows its notice, never the person's message.
    #[serde(skip_serializing_if = "Option::is_none")]
    team_wake: Option<tqa_types::TeamWake>,
    /// The gateway's wake of a channel member (revision 16): a client shows its notice, never the person's message.
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_wake: Option<Box<tqa_types::ChannelWake>>,
    /// A team member's first turn, with its lead's brief (GW-I-300): a client shows its notice, not the frame.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    lead_brief: bool,
    /// A turn no person typed (ADR-0042): a watcher's wake or another task's message. A client shows whose it is, never
    /// the gateway's sentence as the person's message; its owner may cancel it.
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<Box<tqa_types::TurnOrigin>>,
    /// Dropped with an environment that didn't start, it goes again by itself (GW-I-849); never on one that was given up
    /// (GW-I-862).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    goes_again: bool,
}

/// A watcher's reports that wait, beside the messages and never among them: a page of 18.6, left open over the upgrade, refuses
/// the whole list at a state it doesn't know, and with it the person's own messages.
#[derive(Serialize)]
struct WaitingLines {
    /// How many wait, also beyond those listed.
    count: i64,
    /// The newest of them, in order.
    items: Vec<Item>,
}

#[derive(Serialize)]
pub(crate) struct Listed {
    items: Vec<Item>,
    /// How far the task's journal went when the list was read, in one snapshot with it: a page whose transcript is
    /// behind keeps what it shows until it has caught up, and a person's turn past it took what waited (GW-I-652).
    seq: i64,
    /// A watcher's reports that wait behind a refused run (ADR-0048).
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting_lines: Option<WaitingLines>,
    /// When the gateway wakes the task again by itself after its runs failed (GW-I-635).
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    next_try_at: Option<time::OffsetDateTime>,
    /// The gateway's own turns that wait for an environment, which didn't start: since when, and when it is tried again
    /// (GW-I-846 to GW-I-849).
    #[serde(skip_serializing_if = "Option::is_none")]
    starts_again: Option<super::started_again::Waiting>,
}

/// A dropped message's reason as its page is told it: one that a page of 18.6 knows, too. An environment too old for the
/// message is one that couldn't start for it, and the `cause` beside it says the rest (GW-I-582); so is whatever a later
/// version stored (GW-I-654).
fn told_reason(stored: String) -> String {
    match stored.as_str() {
        "runtime_start_failed" | "decision_engine_unavailable" | "run_failed" | "run_cancelled" => {
            stored
        }
        _ => "sandbox_failed".into(),
    }
}

/// A stored message as [`list`] reads it.
struct Row {
    ordinal: i64,
    user_id: uuid::Uuid,
    email: String,
    created_at: time::OffsetDateTime,
    updated_at: time::OffsetDateTime,
    execution_status: String,
    execution_error: Option<String>,
    execution_cause: Option<String>,
    key: String,
    queued_frame: Option<Vec<u8>>,
    held: bool,
    /// Handed to a sandbox, and no run started since.
    handed: bool,
}

/// What one look at the store finds for the list.
struct Read {
    rows: Vec<Row>,
    /// The messages in the journal that nothing answered yet; read only when a message was handed over.
    answered: Vec<crate::events::Message>,
    /// How far the journal went.
    seq: i64,
    /// How many of a watcher's reports wait.
    waiting: i64,
}

/// The task's messages and what the page needs to place them, all in one snapshot.
async fn read(
    state: &State,
    id: &ConversationId,
    conversation: uuid::Uuid,
) -> Result<Read, GatewayError> {
    let mut transaction = state.pool.begin().await?;
    sqlx::query!("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *transaction)
        .await?;
    let waiting = crate::watchers::waiting::count(&mut transaction, conversation).await?;
    // Handed over as the settling after a lost sandbox has it (`manager::settle`): no run started since. Reports that wait may
    // be many: they come last, the newest of them, so they push nobody's message off the list.
    let mut rows = sqlx::query_as!(
        Row,
        "WITH latest AS (SELECT e.lifecycle, e.created_at FROM events e WHERE e.conversation_id=$1 \
         AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1), \
         mine AS (SELECT i.*, i.team_copy_seq IS NULL AND (i.execution_status='sending' OR (i.execution_status='delivered' \
         AND i.updated_at>COALESCE((SELECT created_at FROM latest),'-infinity'::timestamptz) \
         AND COALESCE((SELECT lifecycle FROM latest),'') NOT IN ('run.started','run.resumed'))) AS handed \
         FROM idempotency i WHERE i.conversation_id=$1 AND i.route=$2) \
         SELECT i.ordinal AS \"ordinal!\", i.user_id AS \"user_id!\", u.email::text AS \"email!\", i.created_at AS \"created_at!\", \
         i.updated_at AS \"updated_at!\", i.execution_status AS \"execution_status!\", i.execution_error, i.execution_cause, \
         i.key, i.queued_frame, i.held AS \"held!\", i.handed AS \"handed!\" FROM mine i JOIN users u ON u.id=i.user_id \
         WHERE (i.held OR i.handed OR i.execution_status IN ('queued','waiting') \
             OR (i.execution_status='failed' AND i.execution_error NOT IN ('run_failed','run_cancelled'))) \
         AND i.execution_status<>'cancelled' \
         ORDER BY i.execution_status='waiting', CASE WHEN i.execution_status='waiting' THEN -i.ordinal ELSE i.ordinal END LIMIT $3",
        conversation,
        route(id),
        MAX_LISTED
    )
    .fetch_all(&mut *transaction)
    .await?;
    rows.sort_by_key(|row| (row.execution_status == "waiting", row.ordinal));
    let answered = if rows.iter().any(|row| row.handed) {
        crate::events::unanswered(&mut transaction, &state.storage, conversation).await?
    } else {
        Vec::new()
    };
    let seq = sqlx::query_scalar!(
        "SELECT COALESCE(MAX(seq),0) AS \"seq!\" FROM events WHERE conversation_id=$1",
        conversation
    )
    .fetch_one(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(Read {
        rows,
        answered,
        seq,
        waiting,
    })
}

/// One message for the client, or `None` for a frame that is no message; `known` is what the gateway still knows of why the
/// task's last start failed.
fn item(row: Row, untaken: bool, known: Option<tqa_types::StartCause>) -> Option<Item> {
    let Ok(ClientFrame::UserMessage {
        text,
        attachments,
        team_wake,
        channel_wake,
        lead_brief,
        origin,
        ..
    }) = ClientFrame::parse(row.queued_frame.as_deref()?)
    else {
        return None;
    };
    let no_room = row.execution_status == "failed" && row.held && row.execution_error.is_none();
    let (state, sent_at) = match row.execution_status.as_str() {
        "failed" if no_room => ("held", None),
        "queued" if row.held => ("held", None),
        "queued" => ("waiting_for_slot", None),
        "waiting" => ("waiting", None),
        "sending" | "delivered" => ("sent", Some(row.updated_at)),
        _ => ("dropped", None),
    };
    let goes_again = super::started_again::goes_again(
        &row.key,
        &row.execution_status,
        (
            row.execution_error.as_deref(),
            row.execution_cause.as_deref(),
        ),
    );
    // What is stored with it, or else what the gateway still knows of the task's last start.
    let why = row
        .execution_cause
        .as_deref()
        .and_then(tqa_types::StartCause::read)
        .or_else(|| cause(row.execution_error.as_deref(), known));
    Some(Item {
        id: row.ordinal.to_string(),
        text,
        attachments,
        author: Author {
            id: row.user_id,
            email: row.email,
        },
        created_at: row.created_at,
        state,
        cause: if no_room {
            Some(Cause::Room(super::no_room::REASON))
        } else {
            why.filter(|_| state == "dropped").map(Cause::Start)
        },
        reason: (state == "dropped")
            .then_some(row.execution_error)
            .flatten()
            .map(told_reason),
        sent_at,
        taken: untaken.then_some(false),
        team_wake,
        channel_wake,
        lead_brief: lead_brief.is_some(),
        origin,
        goes_again,
    })
}

/// `GET /api/v1/conversations/{id}/messages/queued`: the messages that waited behind a run, oldest first: `held`
/// (still waiting), `dropped` (the run failed or was stopped, or the task's environment never started for the
/// message: GW-I-322) and `sent`, the last two kept for the idempotency retention; and `waiting_for_slot`, a message
/// not behind a run that has not gone out yet (the task waits for a
/// slot or its sandbox is starting), so every viewer can cancel it (GW-I-173). One that was handed to a sandbox and that
/// no run has taken is `sent` with `taken: false`, held or not, also when that sandbox was lost and the next one is not
/// there yet (GW-I-652). Beside them `waiting_lines`, a watcher's reports that wait behind a run whose content was refused
/// (ADR-0048), and when the gateway wakes the task again by itself after failed runs (`next_try_at`, GW-I-635). The gateway's
/// wake of a team reader says so (`team_wake`, GW-I-298), and a member's first turn too (`lead_brief`, GW-I-300), so a client
/// shows its notice rather than the person's message.
///
/// # Errors
/// `404` for a task the caller can't read; a store failure.
pub(crate) async fn list(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
) -> Result<Json<Listed>, GatewayError> {
    conversations::authorize(&state, &user, &id, false).await?;
    let conversation = conversations::uuid(&id)?;
    let (read, next_try_at, starts_again) =
        crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
            let found = read(&state, &id, conversation).await?;
            let next_try = crate::woken_again::next_try(&state, conversation).await?;
            let wakes = crate::woken_again::wakes(&state, conversation).await?;
            let mut connection = state.pool.acquire().await?;
            let starts_again =
                super::started_again::waiting(&mut connection, conversation, &wakes).await?;
            Ok((found, next_try, starts_again))
        })
        .await?;
    let known = state.manager.unsent_cause(conversation);
    let Read {
        rows,
        answered,
        seq,
        waiting,
    } = read;
    let items = rows.into_iter().filter_map(|row| {
        // In the journal, it is the transcript's, whether its run has started or not.
        let untaken = row.handed && !answered.iter().any(|message| message.at >= row.created_at);
        if row.handed && !untaken && !row.held {
            return None;
        }
        item(row, untaken, known)
    });
    let (lines, items): (Vec<Item>, Vec<Item>) = items.partition(|item| item.state == "waiting");
    Ok(Json(Listed {
        items,
        seq,
        waiting_lines: (waiting > 0).then_some(WaitingLines {
            count: waiting,
            items: lines,
        }),
        next_try_at,
        starts_again,
    }))
}

/// `DELETE /api/v1/conversations/{id}/messages/queued/{message_id}`: cancels a message that hasn't been handed to the
/// agent (one held behind a run, or one waiting for its sandbox or for a slot, which withdraws the task from the slot
/// queue), or dismisses a dropped one; only its author or the task's owner may. A team's own turn (a wake or a member's
/// first turn), waiting or dropped, is the gateway's: no one cancels or dismisses it.
///
/// # Errors
/// `404` for an unknown message or a task the caller can't reach, `403` for anyone else, `409 message_sent` once it
/// went out, `409 team_turn` for an agent team's wake or a member's first turn; a store failure.
pub(crate) async fn cancel(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path((id, message)): Path<(ConversationId, String)>,
) -> Result<StatusCode, GatewayError> {
    conversations::authorize(&state, &user, &id, false).await?;
    let conversation = conversations::uuid(&id)?;
    let ordinal: i64 = message.parse().map_err(|_| GatewayError::NotFound)?;
    let (waited_for_slot, message) = cancel_row(&state, &user, &id, conversation, ordinal).await?;
    // Another task's message: whoever sent it would wait for good (GW-I-682).
    if let Some(message) = message {
        crate::task_messages::withdrawn(&state, message);
    }
    // Cancelled before it was granted a slot: the task leaves the slot queue (GW-I-173).
    if waited_for_slot && let Err(error) = state.manager.withdrawn(&id).await {
        tracing::warn!(conversation_id = %id, code = error.code(), "slot queue notice not delivered");
    }
    if let Err(error) = publish(&state.pool, &state.events, &id, None).await {
        tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn cancel_row(
    state: &State,
    user: &User,
    id: &ConversationId,
    conversation: uuid::Uuid,
    ordinal: i64,
) -> Result<(bool, Option<crate::task_messages::Undelivered>), GatewayError> {
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        // The admission lock, then the message's row: the admission's own order (admit_waiting_work takes the task's
        // row before the lock, which this needs no part of, and never a message's row). Under it a grant either
        // committed before this cancel, or comes after and finds the work gone: no slot for a task nothing waits in.
        crate::db::queue(&mut transaction, crate::db::Queue::Key(74_271_012)).await?;
        let row = sqlx::query!(
            "SELECT i.key, i.user_id, i.execution_status, i.execution_error, i.held, i.queued_frame, c.owner_id FROM idempotency i JOIN conversations c ON c.id=i.conversation_id \
             WHERE i.conversation_id=$1 AND i.route=$2 AND i.ordinal=$3 FOR UPDATE OF i",
            conversation,
            route(id),
            ordinal
        )
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(GatewayError::NotFound)?;
        if row.user_id != user.id && row.owner_id != user.id {
            return Err(GatewayError::Forbidden("only its author or the task's owner may cancel a message"));
        }
        // A team's own turn is no one's to cancel (GW-I-299, GW-I-300): cancelled, its key would replay as cancelled,
        // and the reader wouldn't be woken again for what waits, or the member would never get its brief.
        if team_turn(row.queued_frame.as_deref()) {
            return Err(GatewayError::Conflict("team_turn"));
        }
        // Nobody has a message that is queued, whatever its sandbox does (GW-I-595): a turn claims its rows under the same
        // lock, so either the claim comes first, and the row reads `sending` here, or it finds the message gone. A sandbox
        // that was starting for it still starts, and goes when idle (GW-I-173).
        match row.execution_status.as_str() {
            "queued" | "waiting" => {}
            "failed" if row.held => {}
            // Dropped because its environment never started (GW-I-322): dismissed like one a failed run dropped.
            "failed" if start_failed(row.execution_error.as_deref()) => {}
            // Claimed for a turn, or already sent: the agent gets it.
            "sending" | "delivered" => return Err(GatewayError::Conflict("message_sent")),
            _ => return Err(GatewayError::NotFound),
        }
        sqlx::query!(
            "UPDATE idempotency SET execution_status='cancelled',execution_error=NULL,updated_at=CURRENT_TIMESTAMP WHERE key=$1 AND user_id=$2",
            row.key,
            row.user_id
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        tracing::info!(conversation_id = %id, user_id = %user.id, held = row.held, "waiting message cancelled");
        let message = (row.execution_status == "queued")
            .then(|| {
                let why = crate::task_messages::Why::Cancelled;
                crate::manager::unsent::message(id, (&row.key, row.user_id), row.queued_frame.as_deref(), why)
            })
            .flatten();
        Ok((!row.held && row.execution_status == "queued", message))
    })
    .await
}

/// Whether a queued frame is the gateway's turn, not a person's message: an agent team reader's wake, a member's first
/// turn with its lead's brief, or a channel member's wake (revision 16), whose key would replay as cancelled too.
fn team_turn(frame: Option<&[u8]>) -> bool {
    matches!(
        frame.map(ClientFrame::parse),
        Some(Ok(ClientFrame::UserMessage {
            team_wake: Some(_),
            ..
        } | ClientFrame::UserMessage {
            channel_wake: Some(_),
            ..
        } | ClientFrame::UserMessage {
            lead_brief: Some(_),
            ..
        }))
    )
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
