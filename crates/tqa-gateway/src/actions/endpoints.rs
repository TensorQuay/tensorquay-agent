use super::{Action, store::dispatch};
use crate::{GatewayError, app, auth::Authz, request::ApiJson};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;
use std::sync::Arc;
use tqa_types::{ClientFrame, ConversationId, RunId};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Message {
    text: String,
    #[serde(default)]
    attachments: Vec<String>,
    /// The sender's time zone, as their browser names it; absent or null leaves the one kept (GW-I-570).
    #[serde(default)]
    time_zone: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Empty {}

pub(crate) async fn message(
    State(state): State<Arc<app::State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Message>,
) -> Result<Response, GatewayError> {
    // Its own word, which the page has a sentence for: read with the frame it would be a broken one (GW-I-640).
    if body.text.len() > tqa_types::MAX_USER_MESSAGE_BYTES {
        return Err(GatewayError::BodyTooLarge);
    }
    if let Some(zone) = &body.time_zone
        && !tqa_types::valid_time_zone(zone)
    {
        return Err(GatewayError::Invalid {
            field: "time_zone",
            reason: crate::InvalidReason::ParameterInvalid,
        });
    }
    let route = format!("/api/v1/conversations/{id}/messages");
    let action = Action::new(
        &headers,
        route,
        ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: body.text,
            attachments: body.attachments,
            host_keys: Vec::new(),
            left_out: None,
        },
    )?;
    // Before the message is stored: the sandbox it may start reads the zone (GW-I-571).
    if let Some(zone) = &body.time_zone {
        crate::auth::time_zone::keep(&state, user.id, zone).await?;
    }
    // A helper that never read its brief reads it before the person's words (GW-I-842).
    crate::conversations::authorize(&state, &user, &id, false).await?;
    Box::pin(crate::teams::first_turn::before_message(&state, &id)).await?;
    let mut copied = None;
    let response =
        super::store::dispatch_copying(&state, &user, &id, (action, Some(&mut copied))).await;
    // The lead reads the copy with its tools, or is woken for it (ADR-0034, the S6 contract).
    if let Some((team, channel, seq)) = copied {
        state.channels.published(channel, seq);
        crate::teams::wake::soon(&state, team);
    }
    response
}

pub(crate) async fn cancel(
    State(state): State<Arc<app::State>>,
    Authz(user): Authz,
    Path((id, run_id)): Path<(ConversationId, RunId)>,
    headers: HeaderMap,
    ApiJson(_body): ApiJson<Empty>,
) -> Result<Response, GatewayError> {
    let route = format!("/api/v1/conversations/{id}/runs/{run_id}/cancel");
    let action = Action::new(&headers, route, ClientFrame::RunCancel { run_id })?;
    dispatch(&state, &user, &id, action).await
}

/// Send now: stops the run as a cancel does, and the messages waiting behind it are kept, not dropped, so they go out
/// as the next turn once the run has stopped. The stored action's route is what keeps them
/// ([`crate::actions::held::send_now_route`]); for a run that has already ended it changes nothing.
pub(crate) async fn send_now(
    State(state): State<Arc<app::State>>,
    Authz(user): Authz,
    Path((id, run_id)): Path<(ConversationId, RunId)>,
    headers: HeaderMap,
    ApiJson(_body): ApiJson<Empty>,
) -> Result<Response, GatewayError> {
    let route = super::held::send_now_route(&id, run_id.as_str());
    let action = Action::new(&headers, route, ClientFrame::RunCancel { run_id })?;
    dispatch(&state, &user, &id, action).await
}
