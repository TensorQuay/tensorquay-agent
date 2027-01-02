//! A watcher's reports behind a run whose content the model's server refused (ADR-0048 section 14, which amends ADR-0042):
//! they wait instead of starting a run that would be refused as well. A run that ends well lets them go, or their person does
//! (**Send them now**, or going on from an earlier point). After any other failure nothing waits: the next report is the next
//! turn, and nothing is tried again by itself (decided on 29 Dec 2026). Whether they wait is read from the task's journal each
//! time and kept nowhere, so a restart changes nothing. The reports themselves have a state of their own, `waiting`: work that
//! is `queued` starts a sandbox and holds a place.
use super::{ENDED_KEY, sentence};
use crate::{
    GatewayError,
    app::State,
    auth::Authz,
    conversations::{authorize, uuid},
    request::ApiJson,
};
use axum::{extract::Path, http::StatusCode};
use serde::Deserialize;
use sqlx::PgConnection;
use std::{sync::Arc, time::Duration};
use time::OffsetDateTime;
use tqa_types::{ClientFrame, ConversationId, MAX_USER_MESSAGE_BYTES, TurnOrigin};
use uuid::Uuid;

/// The most lines read to fill one turn: the shortest report is over a hundred bytes long.
const READ: i64 = 640;
/// The most bytes of the sentence before lines of which older ones are left out.
const NOTE: usize = 160;
/// The lock that gives out the places (`SandboxManager::admit`).
pub(crate) const PLACES: i64 = 74_271_012;
/// What reports are joined with (`actions::held`).
const SEPARATOR: usize = 2;

/// Whether the content of the task's last run was refused, so that another report would be too. A run that its person left out no
/// longer counts, and a stopped one says nothing either way. What an older runtime's failure was isn't known: it isn't one.
///
/// # Errors
/// Storage failure.
pub(crate) async fn refused(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT e.lifecycle = 'run.failed' AND COALESCE(e.frame->'event'->>'failure' = 'refused', false) AS \"refused!\" \
         FROM events e JOIN conversations c ON c.id = e.conversation_id \
         WHERE e.conversation_id = $1 AND e.lifecycle IN ('run.completed', 'run.failed') AND NOT EXISTS (SELECT 1 \
            FROM jsonb_array_elements(COALESCE(c.left_out, '[]'::jsonb)) AS part \
            WHERE e.seq BETWEEN (part->>'from')::bigint AND (part->>'through')::bigint) \
         ORDER BY e.seq DESC LIMIT 1",
        conversation
    )
    .fetch_optional(connection)
    .await?
    .unwrap_or(false))
}

/// Whether `frame`, about to be stored for the task whose row the caller holds, has to wait: a watcher's report
/// after a refused run. While a run goes it waits behind that as any message does. If the lines may go, those that still wait go
/// first, in the same transaction.
///
/// # Errors
/// Storage failure.
pub(crate) async fn waits(
    connection: &mut PgConnection,
    conversation: Uuid,
    frame: &ClientFrame,
    config: &crate::GatewayConfig,
) -> Result<bool, GatewayError> {
    let line = matches!(frame, ClientFrame::UserMessage { origin: Some(origin), .. }
        if matches!(**origin, TurnOrigin::Watcher { .. }));
    if !line
        || crate::events::run_activity(&mut *connection, conversation)
            .await?
            .unfinished()
    {
        return Ok(false);
    }
    if refused(connection, conversation).await? {
        return Ok(true);
    }
    // In a full workspace this one waits for room as well, and so its task is looked at.
    let full = crate::actions::no_room::full(&mut *connection, conversation, config).await?;
    release(connection, conversation, full).await?;
    Ok(false)
}

/// Puts the reports aside that waited behind a run which failed at `at`, if its content was refused; how many. One that
/// was let go since then isn't touched. A run someone pressed Send now on (`sent_now`, its route) keeps them.
///
/// # Errors
/// Storage failure.
pub(crate) async fn put_aside(
    pool: &sqlx::PgPool,
    conversation: Uuid,
    at: OffsetDateTime,
    sent_now: &str,
) -> Result<u64, GatewayError> {
    if !refused(&mut *pool.acquire().await?, conversation).await? {
        return Ok(0);
    }
    Ok(sqlx::query!(
        "UPDATE idempotency SET execution_status='waiting',held=false,updated_at=CURRENT_TIMESTAMP \
         WHERE conversation_id=$1 AND execution_status='queued' AND updated_at<$2 \
         AND (key LIKE 'watcher-wake:%' OR key LIKE 'watchers-ended:%') \
         AND NOT EXISTS (SELECT 1 FROM idempotency s WHERE s.conversation_id=$1 AND s.route=$3)",
        conversation,
        at,
        sent_now
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The latest stop of each of the task's watchers by the agent or the person, by when the gateway stored it.
///
/// # Errors
/// Storage failure.
pub(crate) async fn stops(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<Vec<(String, OffsetDateTime)>, GatewayError> {
    Ok(sqlx::query!("SELECT frame->'event'->>'watcher' AS \"watcher!\",max(created_at) AS \"at!\" FROM events WHERE conversation_id=$1 AND frame->'event'->>'type'='watcher.ended' AND frame->'event'->>'reason' IN ('stopped_by_agent','stopped_by_person') GROUP BY 1", conversation)
        .fetch_all(connection)
        .await?
        .into_iter()
        .map(|stop| (stop.watcher, stop.at))
        .collect())
}

/// Whether a turn stored at `queued` under `key` is a wake of a watcher that was stopped after it (GW-I-423). A sandbox's
/// end notice is no wake: a later sandbox's watcher of the same id never withdraws it.
pub(crate) fn stopped_watcher(
    (key, origin): (&str, Option<&TurnOrigin>),
    queued: OffsetDateTime,
    stops: &[(String, OffsetDateTime)],
) -> bool {
    match origin {
        Some(TurnOrigin::Watcher { watcher }) if !key.starts_with(ENDED_KEY) => stops
            .iter()
            .any(|(stopped, at)| stopped == watcher && *at > queued),
        _ => false,
    }
}

/// A line that waits.
struct Line {
    key: String,
    user: Uuid,
    stored: OffsetDateTime,
    text: String,
    origin: Option<Box<TurnOrigin>>,
}

/// The newest lines that wait, the newest first; `dropped`, also those that wait for an environment
/// ([`crate::actions::started_again`]). Their rows are taken the oldest first, as everyone takes a task's turns (GW-I-871).
async fn newest(
    connection: &mut PgConnection,
    conversation: Uuid,
    dropped: bool,
) -> Result<Vec<Line>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT key,user_id,queued_frame,created_at FROM idempotency WHERE conversation_id=$1 \
         AND (execution_status='waiting' OR ($3 AND execution_status='failed' AND execution_error=ANY($4) \
         AND starts_with(key,'watcher-wake:'))) AND ordinal IN (SELECT n.ordinal FROM idempotency n WHERE n.conversation_id=$1 \
         AND (n.execution_status='waiting' OR ($3 AND n.execution_status='failed' AND n.execution_error=ANY($4) \
         AND starts_with(n.key,'watcher-wake:'))) ORDER BY n.ordinal DESC LIMIT $2) ORDER BY ordinal FOR UPDATE",
        conversation,
        READ,
        dropped,
        &crate::actions::held::START_FAILED.map(str::to_owned)
    )
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .rev()
        .map(|row| {
            let bytes = row.queued_frame.ok_or(GatewayError::StoreUnavailable)?;
            match ClientFrame::parse(&bytes).map_err(|_| GatewayError::StoreUnavailable)? {
                ClientFrame::UserMessage { text, origin, .. } => Ok(Line {
                    key: row.key,
                    user: row.user_id,
                    stored: row.created_at,
                    text,
                    origin,
                }),
                _ => Err(GatewayError::StoreUnavailable),
            }
        })
        .collect()
}

/// How many of the newest lines fit one turn, by their sizes, the newest first: always the first.
fn fitting(sizes: impl Iterator<Item = usize>) -> usize {
    let mut bytes = NOTE;
    let mut count = 0;
    for size in sizes {
        bytes += size + SEPARATOR;
        if count > 0 && bytes > MAX_USER_MESSAGE_BYTES {
            break;
        }
        count += 1;
    }
    count
}

async fn withdraw(connection: &mut PgConnection, lines: &[Line]) -> Result<(), GatewayError> {
    if lines.is_empty() {
        return Ok(());
    }
    let (keys, users) = named(lines);
    sqlx::query!(
        "UPDATE idempotency SET execution_status='cancelled',updated_at=CURRENT_TIMESTAMP \
         WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))",
        &keys,
        &users
    )
    .execute(connection)
    .await?;
    Ok(())
}

fn named(lines: &[Line]) -> (Vec<String>, Vec<Uuid>) {
    lines
        .iter()
        .map(|line| (line.key.clone(), line.user))
        .unzip()
}

impl Line {
    fn frame(self) -> ClientFrame {
        ClientFrame::UserMessage {
            text: self.text,
            attachments: Vec::new(),
            host_keys: Vec::new(),
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: self.origin,
            left_out: None,
        }
    }
}

/// The lines, in order, as one for each watcher, in the place of its first: a turn is one watcher's, so lines of two that
/// printed in turn would be a turn each (GW-I-736). A sandbox's end stays by itself: it isn't withdrawn as the lines of a
/// stopped watcher are.
fn one_for_each(lines: Vec<Line>) -> Vec<Line> {
    let mut joined: Vec<Line> = Vec::new();
    for line in lines {
        let ended = line.key.starts_with(ENDED_KEY);
        let own = joined.iter_mut().find(|first| {
            !ended && !first.key.starts_with(ENDED_KEY) && first.origin == line.origin
        });
        match own {
            Some(first) => {
                first.text.push_str("\n\n");
                first.text.push_str(&line.text);
            }
            None => joined.push(line),
        }
    }
    joined
}

/// Queues the lines that wait, at most one turn's worth of the newest and one turn for each watcher; the oldest of these then says how many older ones
/// are left out. They count as stored now: hours of waiting give the task no better place than other people's work.
/// Whether any was queued. What isn't queued stays in the task's history, as every line a watcher printed does. In a workspace
/// that takes no turn which no person sent (`full`), they wait for room instead (GW-I-727).
async fn release(
    connection: &mut PgConnection,
    conversation: Uuid,
    full: bool,
) -> Result<bool, GatewayError> {
    if count(&mut *connection, conversation).await? == 0 {
        return Ok(false);
    }
    // The lock of the places, then the rows, as a cancel takes them (GW-I-734).
    crate::db::queue(&mut *connection, crate::db::Queue::Key(PLACES)).await?;
    let lines = newest(&mut *connection, conversation, false).await?;
    let stops = stops(&mut *connection, conversation).await?;
    let (stopped, mut lines): (Vec<_>, Vec<_>) = lines.into_iter().partition(|line| {
        stopped_watcher((&line.key, line.origin.as_deref()), line.stored, &stops)
    });
    withdraw(&mut *connection, &stopped).await?;
    lines.truncate(fitting(lines.iter().map(|line| line.text.len())));
    let all = count(&mut *connection, conversation).await?;
    let left = u64::try_from(all)
        .unwrap_or(0)
        .saturating_sub(lines.len() as u64);
    lines.reverse();
    let mut lines = one_for_each(lines);
    let Some(oldest) = lines.first_mut() else {
        return Ok(false);
    };
    if left > 0 {
        oldest.text.insert_str(0, &sentence::older(left));
    }
    let (keys, users) = named(&lines);
    let frames = lines
        .into_iter()
        .map(|line| serde_json::to_vec(&line.frame()))
        .collect::<Result<Vec<_>, _>>()?;
    sqlx::query!(
        "UPDATE idempotency SET execution_status='cancelled',updated_at=CURRENT_TIMESTAMP \
         WHERE conversation_id=$1 AND execution_status='waiting' \
         AND NOT ((key,user_id) IN (SELECT * FROM unnest($2::text[],$3::uuid[])))",
        conversation,
        &keys,
        &users
    )
    .execute(&mut *connection)
    .await?;
    sqlx::query!(
        "UPDATE idempotency i SET execution_status=CASE WHEN $4 THEN 'failed' ELSE 'queued' END,held=$4, \
         queued_frame=g.frame,created_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP \
         FROM unnest($1::text[],$2::uuid[],$3::bytea[]) AS g(key,user_id,frame) WHERE i.key=g.key AND i.user_id=g.user_id",
        &keys,
        &users,
        &frames,
        full
    )
    .execute(&mut *connection)
    .await?;
    behind_messages(connection, conversation, (&keys, &users)).await?;
    tracing::info!(conversation_id = %conversation, count = keys.len(), left_out = left, "a watcher's waiting lines go");
    Ok(true)
}

/// Puts lines that have just been let go behind the messages that are queued already, each in its order: what was printed hours
/// ago has a run for each watcher, and nobody who writes now is to wait for those (GW-I-742).
async fn behind_messages(
    connection: &mut PgConnection,
    conversation: Uuid,
    (keys, users): (&[String], &[Uuid]),
) -> Result<(), GatewayError> {
    let written = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='queued' \
         AND key NOT LIKE 'watcher-wake:%' AND key NOT LIKE 'watchers-ended:%') AS \"written!\"",
        conversation
    )
    .fetch_one(&mut *connection)
    .await?;
    if !written {
        return Ok(());
    }
    for (key, user) in keys.iter().zip(users) {
        sqlx::query!(
            "UPDATE idempotency SET ordinal=DEFAULT WHERE key=$1 AND user_id=$2",
            key,
            user
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// For the worker of a running sandbox, which hands over what is queued: whether lines were let go now, as none has to
/// wait any more. Not while a run goes.
///
/// # Errors
/// Storage failure.
pub(crate) async fn let_go(
    pool: &sqlx::PgPool,
    conversation: Uuid,
    (config, no_room): (&crate::GatewayConfig, &crate::actions::no_room::Tasks),
) -> Result<bool, GatewayError> {
    let mut transaction = pool.begin().await?;
    if crate::events::run_activity(&mut *transaction, conversation)
        .await?
        .unfinished()
        || refused(&mut transaction, conversation).await?
    {
        return Ok(false);
    }
    let full = crate::actions::no_room::full(&mut transaction, conversation, config).await?;
    let gone = release(&mut transaction, conversation, full).await?;
    transaction.commit().await?;
    if gone && full {
        no_room.waits(conversation);
    }
    Ok(gone)
}

/// Why a task is looked at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Look {
    /// Its lines go if none has to wait.
    Rule,
    /// Its person said so.
    Asked,
}

/// Lets the task's waiting lines go, with a sandbox if it has none, as for any message; nothing when none waits.
///
/// # Errors
/// `409` as a message to the task is refused; storage failure. The lines then still wait.
pub(crate) async fn look(
    state: &Arc<State>,
    id: &ConversationId,
    why: Look,
) -> Result<(), GatewayError> {
    let conversation = uuid(id)?;
    let gone = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        // The task's row first, as a message to it takes it: no run starts or ends until this commits.
        let active = sqlx::query_scalar!(
            "SELECT state FROM conversations WHERE id=$1 FOR UPDATE",
            conversation
        )
        .fetch_one(&mut *transaction)
        .await?
            == "active";
        if !active {
            return Ok(false);
        }
        if why == Look::Rule
            && (crate::events::run_activity(&mut *transaction, conversation)
                .await?
                .unfinished()
                || refused(&mut transaction, conversation).await?)
        {
            return Ok(false);
        }
        crate::workspaces::may_run::hold(&mut transaction, conversation).await?;
        // Refused where a message would be: queued, they would fail before the agent has them (GW-I-737). A person's word goes
        // whatever the workspace's size, or nobody could ask the agent to make room (GW-I-473).
        let asked = why == Look::Asked;
        let full =
            match crate::actions::run_ready(state, &mut transaction, conversation, !asked, asked)
                .await
            {
                Err(GatewayError::Conflict(crate::actions::no_room::REASON)) if !asked => true,
                ready => {
                    ready?;
                    false
                }
            };
        if !release(&mut transaction, conversation, full).await? {
            // Lines of a stopped watcher may have been withdrawn.
            transaction.commit().await?;
            return Ok(true);
        }
        if full {
            transaction.commit().await?;
            state.no_room.waits(conversation);
            return Ok(true);
        }
        let (admission, _slot) = state.manager.admit(&mut transaction, conversation).await?;
        transaction.commit().await?;
        crate::actions::begin(state, id, &admission)?;
        Ok(true)
    })
    .await?;
    if gone {
        tell(state, id).await;
    }
    Ok(())
}

/// After what times the lines are looked at again when they couldn't go with their person's choice: five times within a minute.
const LOOKS: [Duration; 5] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(15),
    Duration::from_secs(25),
];

/// Looks at the task's waiting lines once its person's choice is kept, and answers when that is done. If they can't go yet, or
/// the person's request has ended meanwhile, it goes on by itself: a task without a sandbox has nobody else who would look
/// (GW-I-739). After a minute they wait for a press, the task's next run or the gateway's next start, as before.
pub(crate) async fn look_with_choice(state: &Arc<State>, id: &ConversationId) {
    let (looked, first) = tokio::sync::oneshot::channel();
    let (owned, id) = (Arc::clone(state), id.clone());
    state.tasks.spawn(async move {
        let mut looked = Some(looked);
        let mut waits = LOOKS.iter();
        loop {
            let look = look(&owned, &id, Look::Rule).await;
            if let Some(looked) = looked.take() {
                let _ = looked.send(());
            }
            let Err(error) = look else { return };
            let Some(wait) = waits.next() else {
                tracing::warn!(conversation_id = %id, code = error.code(), "a watcher's waiting lines couldn't go after a choice");
                return;
            };
            tokio::select! {
                () = owned.cancel.cancelled() => return,
                () = tokio::time::sleep(*wait) => {}
            }
        }
    });
    let _ = first.await;
}

/// Tells the task's open pages to read the list again.
async fn tell(state: &State, id: &ConversationId) {
    if let Err(error) = crate::actions::held::publish(&state.pool, &state.events, id, None).await {
        tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
    }
}

/// Looks once, as the gateway starts, at every task whose reports wait: a run may have ended well just before the last gateway
/// did, and a task without a sandbox has no worker to let them go.
pub(crate) fn start(state: &Arc<State>) {
    let owned = Arc::clone(state);
    state.tasks.spawn(async move {
        if let Err(error) = look_at_all(&owned).await {
            tracing::warn!(code = error.code(), "watchers' waiting reports weren't looked at: they go with their task's next good run");
        }
    });
}

async fn look_at_all(state: &Arc<State>) -> Result<(), GatewayError> {
    let tasks = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT DISTINCT i.conversation_id AS \"id!\" FROM idempotency i JOIN conversations c ON c.id=i.conversation_id \
             WHERE i.execution_status='waiting' AND c.state='active'"
        )
        .fetch_all(&state.pool)
        .await?)
    })
    .await?;
    for task in tasks {
        let id: ConversationId = task
            .to_string()
            .parse()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        // One task that can't go now (a workspace that isn't ready, say) keeps none of the others back.
        if let Err(error) = look(state, &id, Look::Rule).await {
            tracing::debug!(conversation_id = %id, code = error.code(), "a watcher's waiting lines couldn't go yet");
        }
    }
    Ok(())
}

/// The agent or the person stopped `watcher`: its lines that still wait are withdrawn (GW-I-423).
pub(crate) fn stopped(state: &Arc<State>, id: &ConversationId, watcher: String) {
    let (owned, id) = (Arc::clone(state), id.clone());
    state.tasks.spawn(async move {
        match withdraw_of(&owned, &id, &watcher).await {
            Ok(false) => {}
            Ok(true) => tell(&owned, &id).await,
            Err(error) => {
                // They are withdrawn when they would go.
                tracing::warn!(conversation_id = %id, code = error.code(), "a stopped watcher's waiting lines weren't withdrawn yet");
            }
        }
    });
}

async fn withdraw_of(
    state: &State,
    id: &ConversationId,
    watcher: &str,
) -> Result<bool, GatewayError> {
    let conversation = uuid(id)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        // The lock of the places before the rows, as whoever lets them go or throws them away (GW-I-754).
        crate::db::queue(&mut transaction, crate::db::Queue::Key(PLACES)).await?;
        let mut lines = newest(&mut transaction, conversation, true).await?;
        lines.retain(|line| {
            !line.key.starts_with(ENDED_KEY)
                && matches!(line.origin.as_deref(), Some(TurnOrigin::Watcher { watcher: own }) if own == watcher)
        });
        withdraw(&mut transaction, &lines).await?;
        transaction.commit().await?;
        Ok(!lines.is_empty())
    })
    .await
}

/// How many of a watcher's reports wait.
///
/// # Errors
/// Storage failure.
pub(crate) async fn count(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<i64, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT count(*) AS \"count!\" FROM idempotency WHERE conversation_id=$1 AND execution_status='waiting'",
        conversation
    )
    .fetch_one(connection)
    .await?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Empty {}

/// `POST /api/v1/conversations/{id}/watchers/lines/send` `{}`: **Send them now**. `204`; with none waiting nothing happens,
/// so the same press again does no harm.
///
/// # Errors
/// `403` for another person's task, `404` for a missing one; `409` as a message to the task is refused; a store failure.
pub(crate) async fn send(
    axum::extract::State(state): axum::extract::State<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    ApiJson(Empty {}): ApiJson<Empty>,
) -> Result<StatusCode, GatewayError> {
    authorize(&state, &user, &id, false).await?;
    look(&state, &id, Look::Asked).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The lines to throw away.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Discard {
    /// The newest one the person has seen, by its id in the list.
    through: String,
}

/// `POST /api/v1/conversations/{id}/watchers/lines/drop` `{"through"}`: throws away the lines that wait, up to the newest
/// one that the person has seen. `204`. The agent never gets them; they stay in the task's history.
///
/// # Errors
/// `403` for another person's task, `404` for a missing one; `400` for a `through` that is no id; a store failure.
pub(crate) async fn discard(
    axum::extract::State(state): axum::extract::State<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    ApiJson(input): ApiJson<Discard>,
) -> Result<StatusCode, GatewayError> {
    authorize(&state, &user, &id, false).await?;
    let conversation = uuid(&id)?;
    let through: i64 = input.through.parse().map_err(|_| GatewayError::Invalid {
        field: "through",
        reason: crate::InvalidReason::ParameterInvalid,
    })?;
    let dropped = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        // The lock of the places before the rows, as whoever lets them go (GW-I-740).
        crate::db::queue(&mut transaction, crate::db::Queue::Key(PLACES)).await?;
        let dropped = sqlx::query!(
            "UPDATE idempotency SET execution_status='cancelled',updated_at=CURRENT_TIMESTAMP \
             WHERE conversation_id=$1 AND execution_status='waiting' AND ordinal<=$2",
            conversation,
            through
        )
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        transaction.commit().await?;
        Ok(dropped)
    })
    .await?;
    if dropped > 0 {
        tracing::info!(conversation_id = %id, user_id = %user.id, count = dropped, "a watcher's waiting lines were thrown away");
        tell(&state, &id).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
#[path = "waiting_tests.rs"]
mod tests;
