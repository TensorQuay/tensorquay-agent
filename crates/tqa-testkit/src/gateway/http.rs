//! Authenticated history paging and a bounded streaming hop to the existing model fake.
use super::{GatewayRequest, MAX_FRAMES, Shared, TaskSend, seq};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, Request, StatusCode},
    response::{IntoResponse, Response},
};
use std::sync::{Arc, PoisonError};
use tqa_types::{ClientFrame, Seq, ServerFrame};

/// How long the fake gateway's relay waits for a body or an upstream answer before answering 413 or 502: its own
/// behaviour, which a test may observe, so it is not scaled with the harness's liveness waits.
const RELAY_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

pub(super) fn authorize(shared: &Shared, headers: &HeaderMap, path: &str) -> bool {
    let authenticated =
        headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(shared.bearer.as_str());
    let mut data = shared.data.lock().unwrap_or_else(PoisonError::into_inner);
    if data.requests.len() >= MAX_FRAMES {
        return false;
    }
    let protocol_revision = headers
        .get(tqa_types::PROTOCOL_REVISION_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= 16)
        .map(str::to_owned);
    data.requests.push(GatewayRequest {
        path: path.into(),
        authenticated,
        protocol_revision,
    });
    data.bound && authenticated
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Page {
    #[serde(default)]
    after: u64,
    limit: Option<usize>,
    /// The page's size, and a first page's beginning (revision 19).
    bytes: Option<usize>,
    from: Option<String>,
}
pub(super) async fn history(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> Response {
    if !authorize(&shared, &headers, "/runtime/history") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let mut held = shared.history_held.subscribe();
    let released = tokio::select! {
        released = held.wait_for(|held| !held) => released.is_ok(),
        () = shared.cancel.cancelled() => false,
    };
    let away = shared
        .history_away
        .load(std::sync::atomic::Ordering::SeqCst);
    if away || !released {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let data = shared.data.lock().unwrap_or_else(PoisonError::into_inner);
    let revision = match &data.session {
        ClientFrame::SessionConfig {
            gateway_revision, ..
        } => *gateway_revision,
        _ => None,
    };
    let knows = revision >= Some(tqa_types::HISTORY_FROM_SUMMARY_REVISION);
    // As the real one of before: it refuses what it doesn't know.
    let sized = page.bytes.is_some() || page.from.is_some();
    let limit = page.limit.unwrap_or(100);
    let most = if knows { 1000 } else { 100 };
    if !(1..=most).contains(&limit) || (sized && !knows) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let mut answer = serde_json::Map::new();
    let mut after = Seq::from(page.after);
    if page.from.is_some() {
        let choices = data.stored.iter().filter_map(|frame| match frame {
            ServerFrame::Event {
                seq,
                event: tqa_types::Event::HistoryLeftOut { parts },
                ..
            } => Some(serde_json::json!({"seq": seq, "parts": parts})),
            _ => None,
        });
        let mut choices: Vec<serde_json::Value> = choices.collect();
        let order = std::sync::atomic::Ordering::SeqCst;
        if !choices.is_empty()
            && shared
                .choice_late
                .fetch_update(order, order, |late| late.checked_sub(1))
                .is_ok()
        {
            choices.pop();
        }
        answer.insert("choices".into(), choices.into());
    }
    if page.from.as_deref() == Some("summary")
        && let Some((form, begin, head)) = &data.history_head
    {
        after = begin.previous().unwrap_or(Seq::ZERO);
        answer.insert("form".into(), (*form).into());
        answer.insert("head".into(), head.clone());
    }
    let mut left = page.bytes.unwrap_or(usize::MAX);
    let mut items: Vec<ServerFrame> = Vec::new();
    let behind = |frame: &&ServerFrame| seq(frame).is_some_and(|s| s > after);
    for frame in data.stored.iter().filter(behind).take(limit) {
        let size = serde_json::to_vec(frame).map_or(0, |bytes| bytes.len());
        if size > left && !items.is_empty() {
            break;
        }
        left = left.saturating_sub(size);
        items.push(frame.clone());
    }
    drop(data);
    let next_after = items.last().and_then(seq);
    answer.insert("items".into(), serde_json::json!(items));
    answer.insert("next_after".into(), serde_json::json!(next_after));
    Json(answer).into_response()
}
/// `GET /runtime/teams/role`: the scripted role, 404 when the fake has none (an older gateway), or no answer at all
/// while it hangs.
pub(super) async fn team_role(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    if !authorize(&shared, &headers, "/runtime/teams/role") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let route = shared
        .data
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .team_role
        .clone();
    let role = match route {
        super::RoleRoute::Hangs => std::future::pending().await,
        super::RoleRoute::Role(role, reason) => Some((role, reason)),
        super::RoleRoute::Absent => None,
    };
    match role {
        Some((role, None)) => Json(serde_json::json!({"role": role})).into_response(),
        Some((role, Some(reason))) => {
            Json(serde_json::json!({"role": role, "reason": reason})).into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":{"code":"not_found","message":"no such route"}})),
        )
            .into_response(),
    }
}

/// `POST /runtime/teams/members`: the scripted answer.
pub(super) async fn team_start(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    team_answer(&shared, &headers, "/runtime/teams/members").map_or_else(
        || StatusCode::NOT_FOUND.into_response(),
        |(start, _)| (StatusCode::CREATED, Json(start)).into_response(),
    )
}

/// `GET /runtime/teams/messages`: the scripted answer, at once.
pub(super) async fn team_read(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    team_answer(&shared, &headers, "/runtime/teams/messages").map_or_else(
        || StatusCode::NOT_FOUND.into_response(),
        |(_, read)| Json(read).into_response(),
    )
}

/// The scripted answers, for a request with the runtime's token.
fn team_answer(
    shared: &Shared,
    headers: &HeaderMap,
    path: &str,
) -> Option<(serde_json::Value, serde_json::Value)> {
    if !authorize(shared, headers, path) {
        return None;
    }
    shared
        .data
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .team_answers
        .clone()
}

pub(super) async fn channels(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    if !authorize(&shared, &headers, "/runtime/channels") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let channels = shared
        .data
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .channels
        .clone();
    match channels {
        Some(channels) => Json(serde_json::json!({"channels": channels})).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":{"code":"not_found","message":"no such route"}})),
        )
            .into_response(),
    }
}
fn no_route() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({"error":{"code":"not_found","message":"no such route"}})),
    )
        .into_response()
}

/// `GET /runtime/tasks` (ADR-0042): the tasks the test set, or 404 without the routes.
pub(super) async fn tasks(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Response {
    if !authorize(&shared, &headers, "/runtime/tasks") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let tasks = shared
        .data
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .tasks
        .clone();
    tasks.map_or_else(no_route, |tasks| {
        Json(serde_json::json!({ "tasks": tasks })).into_response()
    })
}

/// `POST /runtime/tasks/{id}/messages` (ADR-0042): recorded, and answered with the listed task's id and title; an id
/// the list doesn't have is 404, as the gateway answers it.
pub(super) async fn task_send(
    State(shared): State<Arc<Shared>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let path = format!("/runtime/tasks/{id}/messages");
    let authenticated = authorize(&shared, &headers, &path);
    let Ok(bytes) = to_bytes(body, 1024 * 1024).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let mut data = shared.data.lock().unwrap_or_else(PoisonError::into_inner);
    data.task_sends.push(TaskSend {
        task: id.clone(),
        key,
        body,
        authenticated,
    });
    if !authenticated {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(seconds) = data.task_messages_limit {
        let error = serde_json::json!({"error":{"code":"task_messages_limit",
            "message":"the task has sent its task messages for this hour"}});
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(axum::http::header::RETRY_AFTER, seconds.to_string())],
            Json(error),
        )
            .into_response();
    }
    let Some(tasks) = data.tasks.as_ref() else {
        return no_route();
    };
    match tasks.iter().find(|task| task["id"] == id.as_str()) {
        Some(task) => {
            Json(serde_json::json!({"task": {"id": id, "title": task["title"]}})).into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":{"code":"not_found","message":"record not found"}})),
        )
            .into_response(),
    }
}

pub(super) async fn relay(State(shared): State<Arc<Shared>>, request: Request<Body>) -> Response {
    if !authorize(&shared, request.headers(), request.uri().path()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // Like the real relay, the operation path is kept; only the route prefix is replaced.
    let path = request.uri().path();
    let operation = if path.ends_with("/responses") {
        "responses"
    } else if path.ends_with("/messages") {
        "messages"
    } else {
        "chat/completions"
    };
    let body = tokio::select! {biased;
        ()=shared.cancel.cancelled()=>return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        result=tokio::time::timeout(RELAY_DEADLINE,to_bytes(request.into_body(),2*1024*1024))=>match result {Ok(Ok(body))=>body,_=>return StatusCode::PAYLOAD_TOO_LARGE.into_response()}
    };
    let request = shared
        .client
        .post(format!("{}/{operation}", shared.model_origin))
        .header("content-type", "application/json")
        .body(body);
    let response = tokio::select! {biased;
        ()=shared.cancel.cancelled()=>return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        result=tokio::time::timeout(RELAY_DEADLINE,request.send())=>match result {Ok(Ok(response))=>response,_=>return StatusCode::BAD_GATEWAY.into_response()}
    };
    let status = response.status();
    // Like the real transparent relay, keep the headers a client needs to classify the reply.
    let kept: Vec<_> = ["content-type", "retry-after"]
        .into_iter()
        .filter_map(|name| Some((name, response.headers().get(name)?.clone())))
        .collect();
    let mut result = Response::new(Body::from_stream(response.bytes_stream()));
    *result.status_mut() = status;
    for (name, value) in kept {
        result.headers_mut().insert(name, value);
    }
    result
}
/// `POST /relay/d/{engine}/v1/{point}`: the next scripted decision, standing in for the gateway's engine relay; 503 once
/// the script is spent. The request is recorded by path like every other.
pub(super) async fn decision(
    State(shared): State<Arc<Shared>>,
    Path((engine, point)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !authorize(&shared, &headers, &format!("/relay/d/{engine}/v1/{point}")) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let next = shared
        .data
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .decisions
        .pop_front();
    next.map_or_else(
        || StatusCode::SERVICE_UNAVAILABLE.into_response(),
        |decision| Json(decision).into_response(),
    )
}
