//! `PATCH /conversations/{id}`: rename, pin, keep the desktop sign-in, or pick the route or the MCP servers for the next
//! run (ARCHITECTURE §9).
use super::{Conversation, Record, idempotent::Keyed, service};
use crate::{GatewayError, app::State, auth::User};
use axum::{
    Json,
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tqa_sandbox::ReadinessSource;
use tqa_types::{ClientFrame, ConversationId};

/// The changeable conversation fields; at least one is required.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Patch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pinned: Option<bool>,
    /// Keep the desktop browser's sign-in across runs (ADR-0039 section 6, amended for 18.0): a change reaches the
    /// linked runtime at once and is recorded as a screen notice naming who made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keep_sign_in: Option<bool>,
    /// The catalogue servers for the next run (ADR-0011); refused while a run is active, like a route change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp_servers: Option<Vec<String>>,
    /// The connectors for the next run (ADR-0031); refused while a run is active, like a route change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    connectors: Option<Vec<String>>,
    /// How much the agent thinks from the next run (ADR-0047): a level the route allows, or null for the route's
    /// default; refused while a run is active, like a route change.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[allow(
        clippy::option_option,
        reason = "A change request tells left out (no change) from null (the route's default)."
    )]
    reasoning_level: Option<Option<String>>,
}

/// A field that may be left out (no change), null (back to the default) or given.
#[allow(
    clippy::option_option,
    reason = "Left out, null and a value are three different requests."
)]
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

pub(super) async fn apply(
    state: &State,
    user: &User,
    id: &ConversationId,
    headers: &HeaderMap,
    input: &Patch,
) -> Result<(StatusCode, Json<Value>), GatewayError> {
    let title = checked(state, input)?;
    service::authorize(state, user, id, false).await?;
    let keyed = Keyed::new(
        user.id,
        headers,
        format!("/api/v1/conversations/{id}"),
        input,
    )?;
    let (status, body, changed) = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        if let Some((status, body)) = keyed.begin(state, &mut transaction).await? {
            return Ok((status, body, Changed::NONE));
        }
        let uuid = super::uuid(id)?;
        // The row lock orders this change with event appends, so a run cannot start between the check and the update.
        let current = sqlx::query!("SELECT state,profile,keep_sign_in,model_route,reasoning_level,EXISTS (SELECT 1 FROM templates t WHERE t.name=conversations.template AND 'desktop'=ANY(t.capabilities)) AS \"desktop!\" FROM conversations WHERE id=$1 FOR UPDATE", uuid)
            .fetch_one(&mut *transaction)
            .await?;
        if current.state != "active" {
            return Err(GatewayError::Conflict("conversation_deleted"));
        }
        if let Some(copy) = current.profile {
            within_profile(state, input, &serde_json::from_value(copy)?)?;
        }
        // The switch keeps a desktop's sign-in, and with it the sandbox through idle: without a desktop it would keep
        // a sandbox alive for nothing (the review of 15 Nov 2026).
        if input.keep_sign_in == Some(true) && !current.desktop {
            return Err(GatewayError::Invalid {
                field: "keep_sign_in",
                reason: crate::error::InvalidReason::NoDesktop,
            });
        }
        if (input.route.is_some()
            || input.mcp_servers.is_some()
            || input.connectors.is_some()
            || input.reasoning_level.is_some())
            && crate::events::run_activity(&mut *transaction, uuid)
                .await?
                .unfinished()
        {
            return Err(GatewayError::Conflict("run_active"));
        }
        let level = next_level(state, input, (&current.model_route, current.reasoning_level))?;
        let record = sqlx::query_as!(Record,
            "UPDATE conversations SET reasoning_level=$8,title=COALESCE($2,title),title_source=CASE WHEN $2::text IS NULL THEN title_source ELSE 'person' END,model_route=COALESCE($3,model_route),pinned=COALESCE($4,pinned),mcp_servers=COALESCE($5,mcp_servers),connectors=COALESCE($6,connectors),keep_sign_in=COALESCE($7,keep_sign_in),updated_at=CURRENT_TIMESTAMP WHERE id=$1 RETURNING id,owner_id,title,title_source,model_route,backend,state,template,pinned,keep_sign_in,created_at,updated_at,last_activity_at,workspace_id,mcp_servers,connectors,reasoning_level,profile_id,profile_version,profile->>'name' AS profile_name,profile->>'display_name' AS profile_display_name,EXISTS (SELECT 1 FROM model_routes r WHERE r.name=conversations.profile->>'model_route') AS \"profile_sets_route?\",(profile->>'template') IS NOT NULL AS \"profile_sets_template?\",(profile->>'reasoning_level') IS NOT NULL AS \"profile_sets_reasoning?\"",
            uuid, title, input.route.as_deref(), input.pinned, input.mcp_servers.as_deref(), input.connectors.as_deref(), input.keep_sign_in, level.as_deref()).fetch_one(&mut *transaction).await?;
        // The servers and connectors share the runtime's bound (and one name space, which the file and the API keep apart).
        if record.mcp_servers.len() + record.connectors.len() > crate::config::MAX_MCP_SERVERS {
            return Err(GatewayError::BadRequest(
                "mcp_servers and connectors together name at most 8",
            ));
        }
        let (record_route, record_level) = (record.model_route.clone(), record.reasoning_level.clone());
        let body = serde_json::to_value(Conversation::try_from(record)?)?;
        keyed
            .record_about(&mut transaction, uuid, StatusCode::OK, &body)
            .await?;
        transaction.commit().await?;
        let switched = input
            .keep_sign_in
            .is_some_and(|wanted| wanted != current.keep_sign_in);
        Ok((
            StatusCode::OK,
            body,
            Changed {
                route: (input.route.is_some() || input.reasoning_level.is_some())
                    .then_some((record_route, record_level)),
                keep_sign_in: switched.then_some(input.keep_sign_in.unwrap_or(false)),
            },
        ))
    })
    .await?;
    if let Some((route, level)) = &changed.route {
        model_applied(state, id, (route, level.as_deref()), input.route.is_some()).await?;
    }
    if let Some(on) = changed.keep_sign_in {
        sign_in_switched(state, user, id, on).await;
    }
    // A renamed task's memory digest takes the new name (ADR-0041); never the request's failure.
    if let Some(title) = title {
        crate::files::digest::title_changed(state, id, title).await;
    }
    Ok((status, Json(body)))
}

/// The task's model or level after a change: its runtime hears of it, and with another model, `changed`, what waits for
/// the task wakes it at once (GW-I-620).
///
/// # Errors
/// An id that is no conversation's.
async fn model_applied(
    state: &State,
    id: &ConversationId,
    (route, level): (&str, Option<&str>),
    changed: bool,
) -> Result<(), GatewayError> {
    update_link(state, id, route, level).await;
    if changed {
        crate::woken_again::model_changed(state, super::uuid(id)?).await;
    }
    Ok(())
}

/// The patch's fields checked against the install (something named, known servers, connectors and route, a valid
/// title): the title, when one is named.
fn checked<'a>(state: &State, input: &'a Patch) -> Result<Option<&'a str>, GatewayError> {
    if input.title.is_none()
        && input.route.is_none()
        && input.pinned.is_none()
        && input.keep_sign_in.is_none()
        && input.mcp_servers.is_none()
        && input.connectors.is_none()
        && input.reasoning_level.is_none()
    {
        return Err(GatewayError::BadRequest(
            "a title, a route, a pin, keep_sign_in, mcp_servers, connectors or reasoning_level is required",
        ));
    }
    if let Some(servers) = input.mcp_servers.as_deref() {
        service::allowed_mcp_servers(state, servers)?;
    }
    if let Some(connectors) = input.connectors.as_deref() {
        service::allowed_connectors(state, connectors)?;
    }
    if let Some(route) = input.route.as_deref() {
        service::allowed_route(state, route)?;
    }
    input.title.as_deref().map(service::valid_title).transpose()
}

/// What a patch changed beyond the row, for the steps after the commit.
struct Changed {
    /// The task's route and reasoning level after a patch that changed either, for its runtime.
    route: Option<(String, Option<String>)>,
    /// The switch's new value when the patch flipped it; None when it stayed or wasn't named.
    keep_sign_in: Option<bool>,
}

impl Changed {
    /// A patch answered from its earlier record: nothing changed now.
    const NONE: Self = Self {
        route: None,
        keep_sign_in: None,
    };
}

/// The task's switch flipped (ADR-0039 section 6, amended for 18.0): recorded as a screen notice naming who did it, and
/// told to the linked runtime at once when it speaks revision 15 (an older one keeps wiping at every run's end; a task
/// without a sandbox learns it with its next session.config). Neither failing undoes the row: the setting is the record.
async fn sign_in_switched(state: &State, user: &User, id: &ConversationId, on: bool) {
    let notice = if on {
        crate::screen::Notice::SignInKept
    } else {
        crate::screen::Notice::SignInReleased
    };
    if let Err(error) = crate::screen::record(state, id, user, notice).await {
        tracing::warn!(
            code = error.code(),
            "a sign-in switch's notice wasn't recorded"
        );
    }
    if state
        .links
        .sandbox(id)
        .is_some_and(|(_, revision)| revision >= tqa_types::KEEP_SIGN_IN_REVISION)
        && let Err(error) = state
            .links
            .deliver(id, ClientFrame::ScreenKeepSignIn { on })
            .await
    {
        tracing::debug!(
            code = error.code(),
            "the sign-in switch didn't reach the runtime; the next session.config carries it"
        );
    }
}

/// A conversation made from a profile only narrows its servers and connectors, and keeps the route it sets
/// (ADR-0012 decision 4) for as long as that model exists: once it was deleted, another may be chosen (GW-I-616).
///
/// # Errors
/// `422 set_by_profile` for a server or connector outside the profile's set, or another route than the profile's.
fn within_profile(
    state: &State,
    input: &Patch,
    profile: &crate::profiles::Profile,
) -> Result<(), GatewayError> {
    let within = |asked: Option<&Vec<String>>, set: &[String]| {
        asked.is_none_or(|asked| asked.iter().all(|name| set.contains(name)))
    };
    if !within(input.mcp_servers.as_ref(), &profile.mcp_servers) {
        return Err(GatewayError::SetByProfile {
            field: "mcp_servers",
        });
    }
    if !within(input.connectors.as_ref(), &profile.connectors) {
        return Err(GatewayError::SetByProfile {
            field: "connectors",
        });
    }
    if let (Some(asked), Some(set)) = (input.route.as_deref(), profile.model_route.as_deref())
        && asked != set
        && state.settings.current().registry.get(set).is_some()
    {
        return Err(GatewayError::SetByProfile { field: "route" });
    }
    // A profile that sets the level keeps it: asking for another, or for the route's default, is refused.
    if let (Some(asked), Some(set)) = (&input.reasoning_level, profile.reasoning_level.as_deref())
        && asked.as_deref() != Some(set)
    {
        return Err(GatewayError::SetByProfile {
            field: "reasoning_level",
        });
    }
    Ok(())
}

/// The task's reasoning level after the patch (ADR-0047): a level asked for, checked against the route it will run
/// on; null for the route's default; on a route change without one, the current level where the new route allows it,
/// else the new route's default; otherwise unchanged.
///
/// # Errors
/// `400 invalid_request` (`level_not_allowed`) for a level the route doesn't allow.
fn next_level(
    state: &State,
    input: &Patch,
    (route, level): (&str, Option<String>),
) -> Result<Option<String>, GatewayError> {
    let route = input.route.as_deref().unwrap_or(route);
    match (&input.reasoning_level, input.route.is_some()) {
        (Some(Some(asked)), _) => {
            service::level_allowed(state, route, asked)?;
            Ok(Some(asked.clone()))
        }
        (Some(None), _) => Ok(None),
        (None, true) => {
            Ok(level.filter(|level| service::level_allowed(state, route, level).is_ok()))
        }
        (None, false) => Ok(level),
    }
}

/// Tells the live runtime of every active task whose route is `name`, or falls back to it, its route as it now is
/// (GW-I-157): a route an administrator changes applies from each task's next message, not its environment's next
/// start. Called after the change is committed and the settings refreshed; never fails the administrator's write.
pub(crate) async fn route_changed(state: &State, name: &str) {
    let settings = state.settings.current();
    let routes: Vec<String> = settings
        .registry
        .names()
        .filter(|route| {
            *route == name
                || settings
                    .registry
                    .get(route)
                    .is_some_and(|entry| entry.fallbacks.iter().any(|fallback| fallback == name))
        })
        .map(str::to_owned)
        .collect();
    // A level the route no longer allows goes: its tasks take the route's default from their next run, and the API
    // reads what is in force (ADR-0047 decision 5). Allowing it again later doesn't bring it back.
    let allowed: Vec<String> = settings
        .registry
        .get(name)
        .and_then(|route| route.reasoning.as_ref())
        .map(|reasoning| reasoning.allowed.clone())
        .unwrap_or_default();
    let tasks = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        sqlx::query!(
            "UPDATE conversations SET reasoning_level=NULL WHERE model_route=$1 AND reasoning_level IS NOT NULL AND NOT (reasoning_level = ANY($2))",
            name,
            &allowed
        )
        .execute(&state.pool)
        .await?;
        Ok(sqlx::query!(
            "SELECT id::text AS \"id!\",model_route,reasoning_level FROM conversations WHERE state='active' AND model_route = ANY($1)",
            &routes
        )
        .fetch_all(&state.pool)
        .await?)
    })
    .await;
    let Ok(tasks) = tasks else {
        tracing::info!(
            route = name,
            "a changed route reaches open tasks at their next registration"
        );
        return;
    };
    for task in tasks {
        if let Ok(id) = task.id.parse::<ConversationId>() {
            update_link(
                state,
                &id,
                &task.model_route,
                task.reasoning_level.as_deref(),
            )
            .await;
        }
    }
    // Those whose runs failed on it are woken at once, not after their pause (GW-I-620).
    crate::woken_again::routes_changed(state, &routes).await;
}

/// Tells a live runtime about the new route. The stored route is authoritative: a runtime that misses this frame
/// receives the same route in the `session.config` of its next registration, and the relay accepts only it.
async fn update_link(state: &State, id: &ConversationId, route: &str, level: Option<&str>) {
    if !state.links.is_ready(id).await {
        return;
    }
    let Some((_, revision)) = state.links.sandbox(id) else {
        return;
    };
    let result = async {
        // One snapshot for the route and its fallbacks (ADR-0028), each at the task's reasoning level (ADR-0047).
        let settings = state.settings.current();
        let (route, fallback_routes) =
            crate::link::snapshots_at(state, &settings.registry, route, level, revision)?;
        let frame = ClientFrame::SessionUpdate {
            route,
            fallback_routes,
        };
        crate::io::bounded(
            state.config.io_timeout(),
            &state.cancel,
            state.links.deliver(id, frame),
        )
        .await
    }
    .await;
    if let Err(error) = result {
        tracing::info!(conversation_id = %id, code = error.code(), "route update reaches the runtime at its next registration");
    }
}
