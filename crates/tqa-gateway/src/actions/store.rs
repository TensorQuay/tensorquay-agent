use super::Action;
use crate::{
    GatewayError,
    app::State,
    auth::{User, token},
    conversations,
};
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use tqa_types::ConversationId;

/// A copy for the lead of what the person typed to a helper, once committed: the team, its channel and the copy's seq.
pub(super) type Copied = Option<(uuid::Uuid, uuid::Uuid, u64)>;

pub(super) async fn dispatch(
    state: &State,
    user: &User,
    id: &ConversationId,
    action: Action,
) -> Result<Response, GatewayError> {
    dispatch_copying(state, user, id, (action, None)).await
}

/// [`dispatch`], and with `copy` (the person's own message route only, never a turn the gateway sends) a message to a
/// helper of a running team is copied for its lead in the same transaction, `copy` naming it once committed.
pub(super) async fn dispatch_copying(
    state: &State,
    user: &User,
    id: &ConversationId,
    (action, mut copy): (Action, Option<&mut Copied>),
) -> Result<Response, GatewayError> {
    conversations::authorize(state, user, id, false).await?;
    prepare(state, user, id, &action.frame).await?;
    // A new message names only uploaded files of the task's workspace: checked before the transaction, never while it
    // holds the task's row, since a microVM's check asks its runtime, whose events wait for that row and whose answer
    // waits behind them (GW-I-552). A key with a record already gets that record's answer, unchecked, so a replayed key
    // keeps its first answer; a record gone by the locked lookup (expired, or purged meanwhile) leaves the check
    // undone, so that pass stores nothing and a second one checks first.
    if let Some(answer) = stored(state, user, id, (&action, copy.as_deref_mut(), false)).await? {
        return Ok(answer);
    }
    stored(state, user, id, (&action, copy, true))
        .await?
        .ok_or(GatewayError::Io)
}

/// Refuses a message to a task whose decision engine is gone or off, whose model no task can start on, or whose model was
/// deleted. The gateway's own `wake` goes through for a deleted one: its run ends at once and says so.
///
/// # Errors
/// `409 decision_engine_unavailable`, `409 model_settings_invalid`, `409 model_gone`, storage failure.
async fn brain_ready(
    state: &State,
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: uuid::Uuid,
    wake: bool,
) -> Result<(), GatewayError> {
    // A profile's decision engine the install no longer has, or has disabled, is refused, never silently
    // replaced by the model's own decisions (ADR-0013 point 6).
    let engine = sqlx::query_scalar!(
        "SELECT profile->>'decision_engine' FROM conversations WHERE id=$1",
        conversation
    )
    .fetch_one(&mut **transaction)
    .await?;
    if let Some(name) = engine
        && !state
            .settings
            .current()
            .decision_engines
            .iter()
            .any(|stored| stored.name == name && stored.enabled)
    {
        return Err(GatewayError::Conflict("decision_engine_unavailable"));
    }
    // A model whose settings the runtime would refuse: said here, before a sandbox is made that could only end
    // while it starts (GW-I-600).
    if let Some(task) = sqlx::query!(
        "SELECT owner_id,model_route FROM conversations WHERE id=$1 AND state='active'",
        conversation
    )
    .fetch_optional(&mut **transaction)
    .await?
    {
        let settings = state.settings.current();
        // Before a sandbox is started for a message that nothing could answer (GW-I-613).
        if !wake && settings.registry.get(&task.model_route).is_none() {
            return Err(GatewayError::Conflict("model_gone"));
        }
        crate::settings::route_reasons::task_can_start(&settings.registry, &task.model_route)?;
    }
    Ok(())
}

/// Refuses a message to a task whose workspace isn't ready, or whose model or decision engine can't run it: nothing is
/// queued. One past its quota refuses only what no `person` sent: theirs goes, or nobody could ask the agent to make room
/// (GW-I-473), and the live check bounds what its run may add. In a microVM the size refuses nothing: it is what the
/// disk's image ever took, which freeing files never lowers, and the image is its own hard limit.
///
/// # Errors
/// `409 workspace_not_ready`, `409 workspace_copy_failed`, `409 workspace_quota`, `409 desktop_needs_docker`, those of
/// [`brain_ready`].
pub(crate) async fn run_ready(
    state: &State,
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: uuid::Uuid,
    wake: bool,
    person: bool,
) -> Result<(), GatewayError> {
    let workspace = sqlx::query!("SELECT w.state, w.size_bytes, w.quota_bytes FROM workspaces w JOIN conversations c ON c.workspace_id=w.id WHERE c.id=$1", conversation)
        .fetch_one(&mut **transaction)
        .await?;
    if workspace.state != "ready" {
        return Err(crate::workspaces::not_ready(&workspace.state));
    }
    let quota = crate::workspaces::quota(&state.config, workspace.quota_bytes);
    if !person
        && workspace
            .size_bytes
            .and_then(|size| u64::try_from(size).ok())
            .is_some_and(|size| size > quota)
        && !in_microvm(transaction, conversation).await?
    {
        return Err(GatewayError::Conflict("workspace_quota"));
    }
    // It was switched to a Desktop before that was refused, or its environment has become one since (GW-I-743).
    if person && desktop_in_microvm(transaction, conversation).await? {
        return Err(GatewayError::Conflict("desktop_needs_docker"));
    }
    brain_ready(state, transaction, conversation, wake).await
}

/// Whether the task's next start would be a Desktop in a microVM, which none can start. One that runs, or is starting, goes
/// on with the environment it has, also when an administrator has turned that into a Desktop since (GW-I-744).
async fn desktop_in_microvm(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: uuid::Uuid,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM conversations c JOIN templates t ON t.name=c.template WHERE c.id=$1 AND c.backend='firecracker' AND 'desktop'=ANY(t.capabilities) \
         AND NOT EXISTS (SELECT 1 FROM sandbox_instances s WHERE s.conversation_id=c.id AND s.phase IN ('starting','live'))) AS \"never!\"",
        conversation
    )
    .fetch_one(&mut **transaction)
    .await?)
}

/// Whether the task's workspace is a microVM's image.
async fn in_microvm(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: uuid::Uuid,
) -> Result<bool, GatewayError> {
    let task = sqlx::query!(
        "SELECT workspace_id, backend FROM conversations WHERE id=$1",
        conversation
    )
    .fetch_one(&mut **transaction)
    .await?;
    Ok(task.backend == "firecracker")
}

/// Whether the task would take another task's message now, asked before that message's files are placed in its workspace
/// (GW-I-632). It stores and holds nothing, and [`stored`] asks the same again: what changes in between is refused there.
///
/// # Errors
/// As the message route: a person who may no longer run the task, those of [`run_ready`], `429 messages_waiting`.
pub(super) async fn would_take(state: &State, id: &ConversationId) -> Result<(), GatewayError> {
    let conversation = conversations::uuid(id)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        crate::workspaces::may_run::refuse(&mut transaction, conversation).await?;
        // Another task's message is refused like a person's when the model is gone.
        run_ready(state, &mut transaction, conversation, false, false).await?;
        let most = state.config.limits.action_capacity;
        room(&mut transaction, id, conversation, (true, most)).await?;
        transaction.rollback().await?;
        Ok(())
    })
    .await
}

/// One pass of [`dispatch_copying`]: the files checked unless `checks` is off and the key has a record, then the
/// transaction. `None` when the check was skipped for a record that the locked lookup no longer finds.
async fn stored(
    state: &State,
    user: &User,
    id: &ConversationId,
    (action, mut copy, checks): (&Action, Option<&mut Copied>, bool),
) -> Result<Option<Response>, GatewayError> {
    let conversation = conversations::uuid(id)?;
    let hash = token::digest(&format!("{}:{}", user.id, action.key));
    let lock = i64::from_be_bytes(hash[..8].try_into().map_err(|_| GatewayError::Io)?);
    let retention = f64::from(state.config.limits.idempotency_hours) * 3600.0;
    let attachments = matches!(action.frame, tqa_types::ClientFrame::UserMessage { .. });
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        // Its refusal waits for the transaction's own refusals before it, as when it ran there: a task that's gone or
        // that the person may no longer run says so first.
        let (recorded, refused) = checked_first(state, user, id, (action, checks)).await?;
        let mut transaction = state.pool.begin().await?;
        crate::db::queue(&mut transaction, crate::db::Queue::Key(lock)).await?;
        // Acquire the write lock before global admission, avoiding a shared-lock upgrade cycle.
        let lifecycle = sqlx::query_scalar!("SELECT state FROM conversations WHERE id=$1 FOR UPDATE", conversation).fetch_one(&mut *transaction).await?;
        if lifecycle != "active" { return Err(GatewayError::Conflict("conversation_deleted")); }
        sqlx::query!("DELETE FROM idempotency WHERE key=$1 AND user_id=$2 AND execution_status NOT IN ('queued','waiting') AND created_at<=CURRENT_TIMESTAMP-make_interval(secs=>$3::double precision)", action.key, user.id, retention).execute(&mut *transaction).await?;
        let cached = sqlx::query!("SELECT route,response_status,response_body,body_hash,execution_status FROM idempotency WHERE key=$1 AND user_id=$2", action.key, user.id)
            .fetch_optional(&mut *transaction).await?;
        if let Some(cached) = cached {
            if cached.route != action.route { return Err(GatewayError::Conflict("idempotency_route")); }
            if cached.body_hash.as_deref() != Some(action.fingerprint.as_slice()) { return Err(GatewayError::IdempotencyKeyReused); }
            let status = u16::try_from(cached.response_status).ok().and_then(|value| StatusCode::from_u16(value).ok()).ok_or(GatewayError::StoreUnavailable)?;
            let body = serde_json::from_slice(&cached.response_body).map_err(|_| GatewayError::StoreUnavailable)?;
            return response(status,body,&cached.execution_status).map(Some);
        }
        if recorded {
            return Ok(None);
        }
        // The person may still run this task, and that stays so until this commits (GW-I-461). Before the team's rows:
        // switching the person off holds theirs and then wants the team's (GW-I-444).
        crate::workspaces::may_run::hold(&mut transaction, conversation).await?;
        // A watcher's report behind a refused run is stored to wait: no sandbox starts for it, and it holds no place (ADR-0048).
        if crate::watchers::waiting::waits(&mut transaction, conversation, &action.frame, &state.config).await? {
            let (stored, _) = record(&mut transaction, user, id, conversation, (action, true)).await?;
            transaction.commit().await?;
            if let Err(error) = super::held::publish(&state.pool, &state.events, id, None).await {
                tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
            }
            return response(StatusCode::ACCEPTED, stored, "waiting").map(Some);
        }
        // A team's own turn goes only while its team runs with this task in it, read under the team's and the member's
        // row locks: a stop (`stopping`, or a helper's `stopped`) that comes now waits for this to commit, and its drop
        // then finds the turn; one that came first refuses it here. Read before and stored after the stop's drop, a
        // wake or a first turn stayed queued and ran its task after the end (GW-I-395, GW-I-397).
        if let Some(team) = action.team {
            super::team_runs_with(&mut transaction, team, conversation).await?;
        }
        if let Some(error) = refused {
            return Err(error);
        }
        if attachments {
            // A new run needs a ready workspace within its quota: refused, nothing is queued. The gateway sends its own turns
            // through `send_turn`, which always waits; a person's come by the route.
            match run_ready(state, &mut transaction, conversation, action.wake, !action.always_wait).await {
                // Told once, so it waits for room instead (GW-I-691): no sandbox is asked for, nothing else counts it.
                Err(GatewayError::Conflict(super::no_room::REASON))
                    if super::no_room::told_once(action.wake, &action.frame) =>
                {
                    return no_room(state, transaction, (user, id, conversation), action).await.map(Some);
                }
                ready => ready?,
            }
        }
        // Pressed again while the first press waits, a Stop is that Stop: one answer and no second row (GW-I-631).
        if !attachments && same_stop_waits(&mut transaction, conversation, &action.route).await? {
            return response(StatusCode::ACCEPTED, accepted(id), "queued").map(Some);
        }
        // A new sandbox's slot comes with its admission and is held until its worker is scheduled (PERF-020).
        let (admission, _slot) = state.manager.admit(&mut transaction,conversation).await?;
        // `refuse`: a task that would wait for another task's running sandbox on its workspace is refused.
        if let crate::manager::Admission::WaitingForWorkspace(block) = &admission
            && !block.handoff
            && !action.always_wait
            && state.config.workspaces.busy_policy == crate::config::BusyPolicy::Refuse
        {
            return Err(GatewayError::Conflict("workspace_busy"));
        }
        room(&mut transaction, id, conversation, (attachments, state.config.limits.action_capacity)).await?;
        let (response, held) = record(&mut transaction, user, id, conversation, (action, false)).await?;
        let copied = copy_for_lead(&mut transaction, state, (conversation, user), (action, copy.is_some(), held)).await?;
        transaction.commit().await?;
        if let Some(copy) = copy.as_deref_mut() {
            *copy = copied;
        }
        // Again now the message is stored: a title call that looked for waiting messages before it was misses none.
        if matches!(action.frame, tqa_types::ClientFrame::UserMessage { .. }) {
            crate::relay::title::interrupt(state, id);
        }
        if held && let Err(error) = super::held::publish(&state.pool, &state.events, id, None).await {
            tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
        }
        begin(state, id, &admission)?;
        self::response(StatusCode::ACCEPTED,response,"queued").map(Some)
    }).await
}

/// Stores `action`'s turn as one that waits for room, and commits: its answer.
async fn no_room(
    state: &State,
    mut transaction: sqlx::Transaction<'_, sqlx::Postgres>,
    (user, id, conversation): (&User, &ConversationId, uuid::Uuid),
    action: &Action,
) -> Result<Response, GatewayError> {
    let most = state.config.limits.action_capacity;
    super::no_room::space(&mut transaction, conversation, most).await?;
    let (answer, _) = record(&mut transaction, user, id, conversation, (action, false)).await?;
    sqlx::query!(
        "UPDATE idempotency SET execution_status='failed',held=true WHERE key=$1 AND user_id=$2",
        action.key,
        user.id
    )
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    tracing::info!(conversation_id = %id, "a turn waits for room in its full workspace");
    state.no_room.waits(conversation);
    if let Err(error) = super::held::publish(&state.pool, &state.events, id, None).await {
        tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
    }
    response(StatusCode::ACCEPTED, answer, "queued")
}

/// An action's answer: the task took it.
fn accepted(id: &ConversationId) -> serde_json::Value {
    serde_json::json!({"accepted":true, "conversation_id":id})
}

/// The most stops of one task that may wait to go out. Each names a run of its own, so more is no person's doing.
const STOPS_WAITING: usize = 8;

/// Whether a stop recorded under `route` (its run's Stop, or its Send now) hasn't gone out yet.
async fn same_stop_waits(
    transaction: &mut sqlx::PgConnection,
    conversation: uuid::Uuid,
    route: &str,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND route=$2 AND execution_status='queued') AS \"waits!\"",
        conversation,
        route
    )
    .fetch_one(transaction)
    .await?)
}

/// Refuses an action whose kind already fills its place: a message at `[limits] action_capacity` waiting messages, a
/// stop at its own small bound. Each counts its own kind alone: a stop is never refused for the messages that wait
/// behind the run it ends (GW-I-631).
///
/// # Errors
/// `429 messages_waiting` for a message, `429 busy` for a stop, storage failure.
async fn room(
    transaction: &mut sqlx::PgConnection,
    id: &ConversationId,
    conversation: uuid::Uuid,
    (message, messages): (bool, usize),
) -> Result<(), GatewayError> {
    let waiting = sqlx::query_scalar!(
        "SELECT count(*) AS \"waiting!\" FROM idempotency \
         WHERE conversation_id=$1 AND execution_status='queued' AND (route=$2)=$3",
        conversation,
        super::held::route(id),
        message
    )
    .fetch_one(transaction)
    .await?;
    let (most, full) = if message {
        (messages, GatewayError::MessagesWaiting)
    } else {
        (STOPS_WAITING, GatewayError::Busy)
    };
    if usize::try_from(waiting).map_or(true, |waiting| waiting >= most) {
        return Err(full);
    }
    Ok(())
}

/// Starts work on what was just queued for the task, once it is committed, as it was admitted.
///
/// # Errors
/// The gateway is stopping.
pub(crate) fn begin(
    state: &State,
    id: &ConversationId,
    admission: &crate::manager::Admission,
) -> Result<(), GatewayError> {
    match admission {
        // The message is stored: never a 429 for work the gateway kept (PERF-020 on c16).
        crate::manager::Admission::Admitted => state.manager.schedule_admitted(id),
        // Queued behind other work: the admission task starts it and streams its position.
        crate::manager::Admission::Waiting | crate::manager::Admission::WaitingForWorkspace(_) => {
            state.manager.nudge_admission();
            Ok(())
        }
        crate::manager::Admission::Retiring => state.manager.accepted_while_retiring(id),
    }
}

/// A message's files checked before [`stored`]'s transaction: whether the check was skipped for a key with a record
/// (never when `checks`), and the check's refusal.
async fn checked_first(
    state: &State,
    user: &User,
    id: &ConversationId,
    (action, checks): (&Action, bool),
) -> Result<(bool, Option<GatewayError>), GatewayError> {
    let tqa_types::ClientFrame::UserMessage { attachments, .. } = &action.frame else {
        return Ok((false, None));
    };
    let recorded = !checks
        && sqlx::query!("SELECT route,response_status,response_body,body_hash,execution_status FROM idempotency WHERE key=$1 AND user_id=$2", action.key, user.id)
            .fetch_optional(&state.pool).await?.is_some();
    if recorded {
        return Ok((true, None));
    }
    // Boxed: its filesystem walk would otherwise enlarge every action future (clippy::large_futures).
    Ok((
        false,
        Box::pin(crate::files::check_attachments(
            state,
            user,
            id,
            attachments,
        ))
        .await
        .err(),
    ))
}

/// Readies a message's attachments for the check, which comes before the transaction: a sandbox may be started here, so
/// only for a task that may run (GW-I-461). The refusal itself comes only for a key without a record, so a replayed
/// key keeps its answer.
async fn prepare(
    state: &State,
    user: &User,
    id: &ConversationId,
    frame: &tqa_types::ClientFrame,
) -> Result<(), GatewayError> {
    let tqa_types::ClientFrame::UserMessage { attachments, .. } = frame else {
        return Ok(());
    };
    let conversation = conversations::uuid(id)?;
    let may_not = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        crate::workspaces::may_run::why_not(&mut connection, conversation).await
    })
    .await?;
    // Spares a useless attempt for a message that is refused in a moment anyway. What keeps a sandbox from starting for
    // such a person is `SandboxManager::create`'s own question (GW-I-461).
    if may_not.is_none() {
        // The person comes first: a title call holding the route's only slot gives it up.
        crate::relay::title::interrupt(state, id);
        Box::pin(crate::files::prepare_attachments(
            state,
            user,
            id,
            attachments,
        ))
        .await;
    }
    Ok(())
}

/// Records the accepted action as queued, or, when it `waits`, as a watcher's line that does: its response and whether it is
/// a message held behind the run (GW-I-129).
async fn record(
    transaction: &mut sqlx::PgConnection,
    user: &User,
    id: &ConversationId,
    conversation: uuid::Uuid,
    (action, waits): (&Action, bool),
) -> Result<(serde_json::Value, bool), GatewayError> {
    let mut response = accepted(id);
    let message = matches!(&action.frame, tqa_types::ClientFrame::UserMessage { .. });
    // A message waits while the run is in progress, or behind messages still waiting, and goes out with them as one
    // turn when the run ends (GW-I-129); or while the desktop is taken over, until the hand-back (GW-I-219).
    let held = message && !waits && (crate::screen::taken_over(id)
            || crate::events::run_activity(&mut *transaction, conversation).await?.unfinished()
            || sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND route=$2 AND held AND execution_status='queued')", conversation, action.route)
                .fetch_one(&mut *transaction).await?.unwrap_or(false));
    if message {
        sqlx::query!(
            "UPDATE conversations SET last_activity_at=CURRENT_TIMESTAMP WHERE id=$1",
            conversation
        )
        .execute(&mut *transaction)
        .await?;
    }
    // Exact bytes: a message may contain U+0000, which `jsonb` cannot hold.
    let frame = serde_json::to_vec(&action.frame)?;
    let ordinal = sqlx::query_scalar!("INSERT INTO idempotency (key,user_id,route,response_status,response_body,body_hash,conversation_id,queued_frame,execution_status,held) VALUES ($1,$2,$3,202,$4,$5,$6,$7,$9,$8) RETURNING ordinal AS \"ordinal!\"", action.key, user.id, action.route, serde_json::to_vec(&response)?,action.fingerprint.as_slice(),conversation,frame,held,if waits { "waiting" } else { "queued" })
            .fetch_one(&mut *transaction).await?;
    if message {
        // Its id, for the queue's list and cancel, and whether it waits; a replayed key answers the same.
        response["message_id"] = serde_json::json!(ordinal.to_string());
        response["held"] = serde_json::json!(held);
        sqlx::query!(
            "UPDATE idempotency SET response_body=$3 WHERE key=$1 AND user_id=$2",
            action.key,
            user.id,
            serde_json::to_vec(&response)?
        )
        .execute(&mut *transaction)
        .await?;
    }
    Ok((response, held))
}

fn response(
    status: StatusCode,
    body: serde_json::Value,
    execution: &str,
) -> Result<Response, GatewayError> {
    let value = match execution {
        // A client that sent it again learns that it hasn't gone out.
        "queued" | "waiting" => axum::http::HeaderValue::from_static("queued"),
        "delivered" | "sending" => axum::http::HeaderValue::from_static("delivered"),
        "failed" => axum::http::HeaderValue::from_static("failed"),
        "cancelled" => axum::http::HeaderValue::from_static("cancelled"),
        _ => return Err(GatewayError::StoreUnavailable),
    };
    let mut response = (status, Json(body)).into_response();
    response
        .headers_mut()
        .insert("x-tqa-execution-status", value);
    Ok(response)
}

/// A person's message to a helper reaches its lead as a copy (ADR-0034, the S6 contract), when `wanted`: the person's
/// own message route, never a turn the gateway sends. One to a leading lead that is `held` behind its run is copied
/// too, for the lead's next check of the team (GW-I-307).
async fn copy_for_lead(
    transaction: &mut sqlx::PgConnection,
    state: &State,
    (conversation, user): (uuid::Uuid, &User),
    (action, wanted, held): (&Action, bool, bool),
) -> Result<Copied, GatewayError> {
    match &action.frame {
        tqa_types::ClientFrame::UserMessage { text, .. }
            if wanted && state.config.agent_teams.enabled =>
        {
            let copied = crate::teams::people_write::copy_for_lead(
                &mut *transaction,
                (conversation, user),
                text,
            )
            .await?;
            if copied.is_some() || !held {
                return Ok(copied);
            }
            crate::teams::people_write::copy_to_lead(
                transaction,
                (conversation, user),
                (text, &action.key),
            )
            .await
        }
        _ => Ok(None),
    }
}
