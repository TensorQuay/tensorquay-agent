//! Going on from an earlier point of a task (ADR-0048, sections 4 to 7): the person names a message, and it and all after
//! it are left out of what the model gets, until they bring it back. The gateway keeps the list with the task and every
//! later turn carries it (`manager::held`); no event is written here, and the task's open pages are told the new list.
use super::service;
use crate::{
    GatewayError,
    app::State,
    auth::{Authz, User},
    events::{Message, messages},
    request::ApiJson,
    storage::Storage,
    wire::{db_sequence, from_db_sequence},
};
use axum::{
    Json,
    extract::{Path, Query, State as AppState},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::sync::Arc;
use time::OffsetDateTime;
use tqa_types::{ConversationId, LeftOutPart, Seq, ServerFrame};
use uuid::Uuid;

/// A point to go on from, and what the page showed when its person chose it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choose {
    /// The first message that is left out.
    from: Seq,
    /// The last event the page has seen.
    last_seq: Seq,
    /// What the page shows as left out.
    left_out: Vec<LeftOutPart>,
}

/// What to bring back, and what the page showed when its person pressed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BringBack {
    /// The first message of the part to bring back; everything when it is missing.
    from: Option<Seq>,
    last_seq: Seq,
    left_out: Vec<LeftOutPart>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Point {
    from: Seq,
}

/// What is left out of the task now.
#[derive(Serialize)]
pub(crate) struct LeftOut {
    left_out: Vec<LeftOutPart>,
}

/// What a point would leave out, for the question that is asked first.
#[derive(Serialize)]
pub(crate) struct Would {
    /// The messages from the point on that aren't left out already.
    messages: i64,
    /// The files that differ from what they were just before the point's message went out, whoever changed them; null when
    /// nobody recorded them then, or they can't be read without starting a sandbox.
    files_changed: Option<usize>,
}

/// `PUT /conversations/{id}/history/left-out`: goes on from before the message at `from`.
///
/// # Errors
/// `403` for anyone but the task's owner, `403 team_helper` on an agent team's helper; `404` when `from` is no message of
/// the task that is still in; `409 run_active`, `message_waiting`, `history_changed`, `message_unanswered`,
/// `helpers_started`, `too_many_left_out`; `400` for a request that doesn't say what the page has seen. Nothing is changed by a refusal.
pub(crate) async fn choose(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    ApiJson(input): ApiJson<Choose>,
) -> Result<Json<LeftOut>, GatewayError> {
    let seen = Seen::new(input.last_seq, input.left_out)?;
    let kept = change(
        &state,
        &user,
        &id,
        Asked::Point(db_sequence(input.from)?),
        seen,
    )
    .await?;
    // The choice stands; now a watcher's lines go that waited after a run it leaves out (section 14).
    crate::watchers::waiting::look_with_choice(&state, &id).await;
    Ok(kept)
}

/// `POST /conversations/{id}/history/left-out/bring-back`: brings back one part, or everything. A `POST`, since some
/// proxies drop a `DELETE`'s body.
///
/// # Errors
/// As [`choose`]; `404` when no part begins at `from`.
pub(crate) async fn bring_back(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    ApiJson(input): ApiJson<BringBack>,
) -> Result<Json<LeftOut>, GatewayError> {
    let seen = Seen::new(input.last_seq, input.left_out)?;
    let part = input.from.map(db_sequence).transpose()?;
    change(&state, &user, &id, Asked::Back(part), seen).await
}

/// `GET /conversations/{id}/history/left-out?from=`: what a point there would leave out. Reads only, and starts no
/// sandbox.
///
/// # Errors
/// `403`, `404` as [`choose`]; storage failure.
pub(crate) async fn would(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    Query(point): Query<Point>,
) -> Result<Json<Would>, GatewayError> {
    service::authorize(&state, &user, &id, false).await?;
    let (conversation, from) = (super::uuid(&id)?, db_sequence(point.from)?);
    let messages = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        let kept = chosen(&mut connection, conversation)
            .await?
            .unwrap_or_default();
        let later = messages(
            &mut connection,
            &state.storage,
            conversation,
            (from - 1, None),
        )
        .await?;
        if !is_point(&later, from)? || inside(&kept, from)? {
            return Err(GatewayError::NotFound);
        }
        let mut count = 0;
        for message in later {
            count += i64::from(!holds(&kept, message.seq)?);
        }
        Ok(count)
    })
    .await?;
    // A count that fails is no reason to keep the rest from the person: the question then gives no number.
    let files_changed = crate::files::changes::changed_since(&state, &user, &id, from)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(conversation_id = %id, code = error.code(), "the files changed since a point weren't counted");
            None
        });
    Ok(Json(Would {
        messages,
        files_changed,
    }))
}

/// The task's choice; `None` when it never had one, an empty list when everything was brought back.
///
/// # Errors
/// Storage failure, or a stored list that is none: never read as "nothing is left out".
pub(crate) async fn chosen(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<Option<Vec<LeftOutPart>>, GatewayError> {
    let Some(stored) = sqlx::query_scalar!(
        "SELECT left_out FROM conversations WHERE id = $1",
        conversation
    )
    .fetch_optional(connection)
    .await?
    .flatten() else {
        return Ok(None);
    };
    let parts: Vec<LeftOutPart> =
        serde_json::from_value(stored).map_err(|_| GatewayError::StoreUnavailable)?;
    tqa_types::validate_left_out(&parts).map_err(|_| GatewayError::StoreUnavailable)?;
    Ok(Some(parts))
}

/// What the page had seen when its person pressed: without it a tab that is behind would change what it doesn't show.
struct Seen {
    last: i64,
    left_out: Vec<LeftOutPart>,
}

impl Seen {
    fn new(last: Seq, left_out: Vec<LeftOutPart>) -> Result<Self, GatewayError> {
        tqa_types::validate_left_out(&left_out).map_err(|_| GatewayError::Invalid {
            field: "left_out",
            reason: crate::error::InvalidReason::ListInvalid,
        })?;
        Ok(Self {
            last: db_sequence(last)?,
            left_out,
        })
    }
}

/// What a request asks for.
#[derive(Clone, Copy)]
enum Asked {
    /// To go on from before this message.
    Point(i64),
    /// To bring back the part that begins here, or everything.
    Back(Option<i64>),
}

/// The choice as it would be then.
async fn asked_for(
    connection: &mut PgConnection,
    storage: &Storage,
    conversation: Uuid,
    (asked, seen): (Asked, &Seen),
) -> Result<Vec<LeftOutPart>, GatewayError> {
    let from = match asked {
        Asked::Point(from) => from,
        Asked::Back(part) => return without(&seen.left_out, part),
    };
    let here = (from - 1, Some(from + 1));
    let at = messages(&mut *connection, storage, conversation, here).await?;
    if !is_point(&at, from)? {
        return Err(GatewayError::NotFound);
    }
    let between = match last_before(&seen.left_out, from)? {
        Some(end) => {
            let gap = (end, Some(from));
            let found = messages(connection, storage, conversation, gap).await?;
            !found.is_empty()
        }
        None => false,
    };
    with_point(&seen.left_out, (from, between), seen.last)
}

/// Tells the task's open pages. The change stands, whether or not they hear of it: one that doesn't reads the list with the
/// task.
fn tell(state: &State, id: &ConversationId, left_out: &[LeftOutPart]) {
    let told = state.events.control(
        id,
        ServerFrame::HistoryLeftOutChanged {
            left_out: left_out.to_vec(),
        },
    );
    if let Err(error) = told {
        tracing::debug!(
            code = error.code(),
            "a history.left_out.changed frame wasn't delivered"
        );
    }
}

/// Changes the choice under the task's row lock, which orders it with event appends and with accepted messages: whatever is
/// checked here still holds as it is written.
async fn change(
    state: &State,
    user: &User,
    id: &ConversationId,
    asked: Asked,
    seen: Seen,
) -> Result<Json<LeftOut>, GatewayError> {
    service::authorize(state, user, id, false).await?;
    let conversation = super::uuid(id)?;
    let taken = state.config.io_timeout() * 3;
    let (left_out, changed) = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        let lifecycle = sqlx::query_scalar!(
            "SELECT state FROM conversations WHERE id = $1 FOR UPDATE",
            conversation
        )
        .fetch_one(&mut *transaction)
        .await?;
        if lifecycle != "active" {
            return Err(GatewayError::Conflict("conversation_deleted"));
        }
        quiet(
            &mut transaction,
            &state.storage,
            conversation,
            (seen.last, taken),
        )
        .await?;
        let wanted = asked_for(&mut transaction, &state.storage, conversation, (asked, &seen)).await?;
        let stored = chosen(&mut transaction, conversation).await?;
        // Everything back on a task that no choice is kept for: its journal may hold one all the same, which only a list
        // sent with the next turn ends (`left_out_unreadable`). So the empty list is kept, though nobody sees a change.
        let first = stored.is_none() && matches!(asked, Asked::Back(None));
        let kept = stored.unwrap_or_default();
        // The same press again, or the other tab's same press: the answer is what it was, and nothing changes.
        if kept == wanted && !first {
            return Ok((wanted, false));
        }
        if kept != seen.left_out {
            return Err(GatewayError::Conflict("history_changed"));
        }
        if let Asked::Point(from) = asked
            && before_helpers(&mut transaction, conversation, from).await?
        {
            return Err(GatewayError::Conflict("helpers_started"));
        }
        if wanted.len() > tqa_types::MAX_LEFT_OUT_PARTS {
            return Err(GatewayError::Conflict("too_many_left_out"));
        }
        sqlx::query!(
            "UPDATE conversations SET left_out = $2 WHERE id = $1",
            conversation,
            serde_json::to_value(&wanted)?
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        tracing::info!(conversation_id = %id, parts = wanted.len(), "what is left out of a task was changed");
        Ok((wanted, !first))
    })
    .await?;
    if changed {
        tell(state, id, &left_out);
    }
    Ok(Json(LeftOut { left_out }))
}

/// Refuses while a run goes, while a message waits or is on its way to the runtime, when something is newer than the page's
/// last event, when the newest message has no answer yet, and on an agent team's helper.
async fn quiet(
    connection: &mut PgConnection,
    storage: &Storage,
    conversation: Uuid,
    (last, taken): (i64, std::time::Duration),
) -> Result<(), GatewayError> {
    let now = sqlx::query!(
        "SELECT EXISTS (SELECT 1 FROM agent_team_members m WHERE m.conversation_id = $1) AS \"helper!\", \
         EXISTS (SELECT 1 FROM idempotency i WHERE i.conversation_id = $1 AND i.route LIKE '%/messages' \
            AND i.execution_status IN ('queued', 'sending')) AS \"waits!\", \
         (SELECT MAX(i.created_at) FROM idempotency i WHERE i.conversation_id = $1 AND i.route LIKE '%/messages' \
            AND i.execution_status = 'delivered' \
            AND i.updated_at > CURRENT_TIMESTAMP - make_interval(secs => $2)) AS handed, \
         COALESCE((SELECT MAX(e.seq) FROM events e WHERE e.conversation_id = $1), 0) AS \"last!\"",
        conversation,
        taken.as_secs_f64()
    )
    .fetch_one(&mut *connection)
    .await?;
    if now.helper {
        return Err(GatewayError::Denied("team_helper"));
    }
    if crate::events::run_activity(&mut *connection, conversation)
        .await?
        .unfinished()
    {
        return Err(GatewayError::Conflict("run_active"));
    }
    if now.waits
        || match now.handed {
            Some(handed) => on_its_way(&mut *connection, storage, conversation, handed).await?,
            None => false,
        }
    {
        return Err(GatewayError::Conflict("message_waiting"));
    }
    if now.last != last {
        return Err(GatewayError::Conflict("history_changed"));
    }
    // The next runtime starts that message's run by itself, by the choice its journal holds: a new one would come too late,
    // and the run would begin inside the part and end behind it.
    if !crate::events::unanswered(connection, storage, conversation)
        .await?
        .is_empty()
    {
        return Err(GatewayError::Conflict("message_unanswered"));
    }
    Ok(())
}

/// Whether the message that was sent at `handed`, and handed over just now, has no event yet.
async fn on_its_way(
    connection: &mut PgConnection,
    storage: &Storage,
    conversation: Uuid,
    handed: OffsetDateTime,
) -> Result<bool, GatewayError> {
    let before = sqlx::query_scalar!(
        "SELECT MAX(seq) FROM events WHERE conversation_id = $1 AND created_at < $2",
        conversation,
        handed
    )
    .fetch_one(&mut *connection)
    .await?
    .unwrap_or(0);
    let since = messages(connection, storage, conversation, (before, None)).await?;
    Ok(!since.iter().any(|message| message.at >= handed))
}

/// Whether the first of `found`, the task's messages from `from` on, is the one at `from`.
///
/// # Errors
/// Storage failure when its event can't be read: what may be no message is never a point, or the task's next run would
/// fail on a list that its journal doesn't bear out.
fn is_point(found: &[Message], from: i64) -> Result<bool, GatewayError> {
    match found.first().filter(|message| message.seq == from) {
        Some(message) if message.read => Ok(true),
        Some(_) => Err(GatewayError::StoreUnavailable),
        None => Ok(false),
    }
}

/// Whether the task leads a team whose helper was started after the message at `from`: going back there would make the agent
/// forget a helper that may still work (proposed; ADR-0048's third question). A team that has ended has none.
async fn before_helpers(
    connection: &mut PgConnection,
    conversation: Uuid,
    from: i64,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id \
         WHERE t.lead_conversation = $1 AND t.state <> 'ended' AND m.created_at > (SELECT e.created_at FROM events e \
            WHERE e.conversation_id = $1 AND e.seq = $2)) AS \"started!\"",
        conversation,
        from
    )
    .fetch_one(connection)
    .await?)
}

/// Where the last part that lies before `from` ends.
fn last_before(parts: &[LeftOutPart], from: i64) -> Result<Option<i64>, GatewayError> {
    let mut end = None;
    for part in parts {
        let through = db_sequence(part.through)?;
        if through < from {
            end = Some(through);
        }
    }
    Ok(end)
}

/// `parts` with everything from `from` to `last` left out as well: parts after the point go into it, and the last one before
/// it becomes one with it, unless a message lies `between` them. What may lie there else is no turn: the choice's own
/// event, which stands before the message that carried it, or a line that a watcher printed.
///
/// # Errors
/// `404` for a point inside a part that is left out already.
fn with_point(
    parts: &[LeftOutPart],
    (from, between): (i64, bool),
    last: i64,
) -> Result<Vec<LeftOutPart>, GatewayError> {
    if inside(parts, from)? {
        return Err(GatewayError::NotFound);
    }
    let touching = last_before(parts, from)?.filter(|_| !between);
    let mut wanted = Vec::with_capacity(parts.len() + 1);
    let mut begins = from;
    for part in parts {
        let (first, through) = (db_sequence(part.from)?, db_sequence(part.through)?);
        if Some(through) == touching {
            begins = first;
        } else if through < from {
            wanted.push(*part);
        }
    }
    wanted.push(LeftOutPart {
        from: from_db_sequence(begins)?,
        through: from_db_sequence(last)?,
    });
    Ok(wanted)
}

/// `parts` without the one that begins at `from`, or none of them.
///
/// # Errors
/// `404` when no part begins there.
fn without(parts: &[LeftOutPart], from: Option<i64>) -> Result<Vec<LeftOutPart>, GatewayError> {
    let Some(from) = from else {
        return Ok(Vec::new());
    };
    let from = from_db_sequence(from)?;
    let rest: Vec<LeftOutPart> = parts
        .iter()
        .filter(|part| part.from != from)
        .copied()
        .collect();
    if rest.len() == parts.len() {
        return Err(GatewayError::NotFound);
    }
    Ok(rest)
}

/// Whether `at` lies in a part, after its first message: such a turn isn't on the page as one to go on from. At the first
/// message itself the part is only made longer.
fn inside(parts: &[LeftOutPart], at: i64) -> Result<bool, GatewayError> {
    let at = from_db_sequence(at)?;
    Ok(parts
        .iter()
        .any(|part| part.from < at && at <= part.through))
}

/// Whether `at` is left out.
fn holds(parts: &[LeftOutPart], at: i64) -> Result<bool, GatewayError> {
    let at = from_db_sequence(at)?;
    Ok(parts
        .iter()
        .any(|part| part.from <= at && at <= part.through))
}

#[cfg(test)]
#[path = "left_out_tests.rs"]
mod tests;
