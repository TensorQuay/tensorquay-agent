use crate::{GatewayError, app, stream::EventQuery};
use axum::{
    Json,
    extract::{ConnectInfo, Query, State},
    http::HeaderMap,
};
use serde::Deserialize;
use std::{net::SocketAddr, sync::Arc};
use tqa_types::Seq;

/// The most a page asked for by its size holds, in bytes.
const MOST_BYTES: u32 = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Page {
    after: Option<u64>,
    limit: Option<u32>,
    /// Ends the page before this many bytes, too, with one event at least. A runtime asks so from revision 19 on.
    bytes: Option<u32>,
    /// A task's first page: with every choice of what is left out, and from the last summary on when that is known.
    from: Option<From>,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum From {
    Start,
    Summary,
}

pub(crate) async fn history(
    State(state): State<Arc<app::State>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(page): Query<Page>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, GatewayError> {
    let token = crate::auth::token::bearer(&headers)?;
    let (conversation, _) = state
        .runtime_tokens
        .resolve(&token, peer.ip())
        .await?
        .ok_or(GatewayError::Unauthorized)?;
    let most = state.config.limits.page_size;
    let query = EventQuery {
        after: page.after,
        // Asked for by its size, a page may simply be shorter than asked: an administrator may have set less.
        limit: page.limit.map(|limit| {
            if page.bytes.is_some() {
                limit.min(most)
            } else {
                limit
            }
        }),
        stream: None,
        protocol: None,
    };
    let (mut after, limit) = query.page(most)?;
    if page
        .bytes
        .is_some_and(|bytes| !(1..=MOST_BYTES).contains(&bytes))
    {
        return Err(GatewayError::BadRequest("page bytes are out of bounds"));
    }
    if page.from.is_some() && page.after.is_some() {
        return Err(GatewayError::BadRequest(
            "a first page has no place it comes after",
        ));
    }
    let mut answer = serde_json::Map::new();
    if let Some(from) = page.from {
        let id = crate::conversations::uuid(&conversation)?;
        // Before the events: one stored meanwhile is behind them, and its runtime reads it there.
        let choices = state.events.choices(id).await?;
        let choices: Vec<_> = choices
            .into_iter()
            .map(|(seq, parts)| serde_json::json!({"seq": seq, "parts": parts}))
            .collect();
        answer.insert("choices".into(), choices.into());
        if from == From::Summary
            && let Some(head) = crate::heads::given(&state, id).await?
        {
            after = head.begin.previous().unwrap_or(Seq::ZERO);
            let head = serde_json::to_value(head).map_err(|_| GatewayError::StoreUnavailable)?;
            answer.insert("form".into(), tqa_types::HISTORY_HEAD_FORM.into());
            answer.insert("head".into(), head);
        }
    }
    let frames = match page.bytes {
        Some(bytes) => {
            let bounds = (limit, bytes);
            state
                .events
                .read_sized(&conversation, after, bounds)
                .await?
        }
        None => state.events.read(&conversation, after, limit).await?,
    };
    let next_after = frames.last().and_then(crate::wire::sequence);
    answer.insert("items".into(), serde_json::json!(frames));
    answer.insert("next_after".into(), serde_json::json!(next_after));
    Ok(Json(answer.into()))
}
