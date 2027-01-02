//! SSE framing and a checked replay cursor with a bounded live subscription.

mod endpoint;
mod options;
mod session;
mod snapshot;
pub(crate) use endpoint::events;
pub(crate) use options::EventQuery;

use crate::{GatewayError, wire};
use axum::response::sse::{Event, KeepAlive};
use std::time::Duration;
use tqa_types::ServerFrame;

pub(crate) fn encode(frame: &ServerFrame) -> Result<Event, GatewayError> {
    let data = serde_json::to_string(frame).map_err(GatewayError::from)?;
    let event = Event::default().data(data);
    Ok(
        wire::sequence(frame)
            .map_or_else(|| event.clone(), |seq| event.clone().id(seq.to_string())),
    )
}

/// A page counts on a sign of life this often, and calls the connection lost some seconds later (GW-U-399).
const AT_LATEST: Duration = Duration::from_secs(15);

/// The sign of life of a quiet stream, a task's or a channel's: an event of its own name, since no page hears a comment. It has
/// no id, so a reconnect resumes where it would have, and its data is an object as every record's, for a reader that takes
/// each `data:` line. It comes after `interval`, the installation's setting, and at the latest after [`AT_LATEST`].
pub(crate) fn alive(interval: Duration) -> KeepAlive {
    KeepAlive::new()
        .interval(interval.min(AT_LATEST))
        .event(Event::default().event("alive").data(r#"{"type":"alive"}"#))
}

#[cfg(test)]
mod tests;
