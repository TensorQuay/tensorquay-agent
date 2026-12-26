//! `GET /api/v1/admin/routes/{name}/uses` (GW-I-617): who uses a model, asked before it is deleted. The delete isn't
//! refused for them, since each can take another model; the page says who they are first.
use super::{require_admin, route_input::name};
use crate::{GatewayError, app::State, auth::Authz, teams::people::enabled};
use axum::{
    Json,
    extract::{Path, State as AppState},
};
use serde::Serialize;
use std::sync::Arc;

/// Counts, and only names an administrator sees elsewhere: no task's title or owner, and no personal profile's name.
#[derive(Debug, Serialize)]
pub(crate) struct Uses {
    /// Tasks on the model that aren't deleted.
    conversations: i64,
    /// Those with activity in the last seven days.
    recent_conversations: i64,
    /// Those with a watcher running.
    watching: i64,
    /// The shared agent profiles that set it, by display name.
    profiles: Vec<String>,
    /// Personal agent profiles that set it.
    personal_profiles: i64,
    /// Whether new helpers use it: the agent teams' setting, or the configuration file's where none is set.
    helpers: bool,
}

/// `GET /api/v1/admin/routes/{name}/uses` (administrator, session or token).
///
/// # Errors
/// `400 invalid_request`, `403`, `404` for a model that isn't there, store failure.
pub(crate) async fn uses(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path(route): Path<String>,
) -> Result<Json<Uses>, GatewayError> {
    require_admin(&user)?;
    name(&route)?;
    if state.settings.current().registry.get(&route).is_none() {
        return Err(GatewayError::NotFound);
    }
    crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        read(&state, &route),
    )
    .await
    .map(Json)
}

async fn read(state: &State, route: &str) -> Result<Uses, GatewayError> {
    let mut connection = state.pool.acquire().await?;
    let tasks = sqlx::query!(
        "SELECT count(*) AS \"all!\", count(*) FILTER (WHERE last_activity_at > CURRENT_TIMESTAMP - interval '7 days') AS \"recent!\" \
         FROM conversations WHERE model_route=$1 AND state='active'",
        route
    )
    .fetch_one(&mut *connection)
    .await?;
    // Only a task with a sandbox can have a watcher running, and the installation bounds those.
    let sandboxes = sqlx::query_scalar!(
        "SELECT c.id FROM conversations c JOIN sandbox_instances s ON s.conversation_id=c.id \
         WHERE c.model_route=$1 AND c.state='active'",
        route
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut watching = 0;
    for conversation in sandboxes {
        watching += i64::from(crate::watchers::runs(&mut *connection, conversation).await?);
    }
    let profiles = sqlx::query_scalar!(
        "SELECT COALESCE(document->>'display_name', name) AS \"name!\" FROM agent_profiles \
         WHERE owner_id IS NULL AND document->>'model_route'=$1 ORDER BY 1",
        route
    )
    .fetch_all(&mut *connection)
    .await?;
    let personal_profiles = sqlx::query_scalar!(
        "SELECT count(*) AS \"count!\" FROM agent_profiles WHERE owner_id IS NOT NULL AND document->>'model_route'=$1",
        route
    )
    .fetch_one(&mut *connection)
    .await?;
    let set = super::agent_teams::member_route(&mut connection).await?;
    let helpers = set
        .as_deref()
        .or(state.config.agent_teams.member_route.as_deref());
    Ok(Uses {
        conversations: tasks.all,
        recent_conversations: tasks.recent,
        watching,
        profiles,
        personal_profiles,
        helpers: helpers == Some(route) && enabled(state).is_ok(),
    })
}
