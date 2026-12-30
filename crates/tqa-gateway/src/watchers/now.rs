//! The watchers that run now, as the task's runtime says outside the journal (`watchers.now`, revision 19). During a run the
//! journal has neither a start nor an end (a run's events follow one another without a gap), so while the runtime is
//! linked its word goes before the journal's: for the list, for Stop watchers and for the open pages (GW-I-634). What
//! holds a slot, a workspace or a sandbox still goes by the journal: a run holds all three anyway.
use super::Running;
use crate::{GatewayError, app::State};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tqa_types::{ConversationId, ErrorCode, RunningWatcher, ServerFrame};
use uuid::Uuid;

/// The runtime of link `generation` said which watchers run. The list is kept before the pages hear of it, so a page
/// that asks at once gets it.
///
/// # Errors
/// `invalid_frame` when a start is no time that exists; nothing is kept or told then.
pub(crate) fn said(
    state: &State,
    conversation: &ConversationId,
    generation: Uuid,
    watchers: Vec<RunningWatcher>,
) -> Result<(), GatewayError> {
    for watcher in &watchers {
        started(watcher).map_err(|_| GatewayError::Protocol(ErrorCode::InvalidFrame))?;
    }
    state
        .links
        .says_watchers(conversation, generation, watchers.clone())?;
    state
        .events
        .control(conversation, ServerFrame::WatchersNow { watchers })
}

/// The watchers running in the task's sandbox, oldest first: as its linked runtime says, else by the journal.
///
/// # Errors
/// Storage failure.
pub(super) async fn listed(
    state: &State,
    id: &ConversationId,
    conversation: Uuid,
) -> Result<Vec<Running>, GatewayError> {
    let Some(watchers) = state.links.watchers(id) else {
        return super::running(&state.pool, conversation).await;
    };
    watchers
        .into_iter()
        .map(|watcher| {
            let started_at = started(&watcher).map_err(|_| GatewayError::StoreUnavailable)?;
            Ok(Running {
                id: watcher.id,
                command: watcher.command,
                started_at,
            })
        })
        .collect()
}

fn started(watcher: &RunningWatcher) -> Result<OffsetDateTime, time::error::Parse> {
    OffsetDateTime::parse(&watcher.started_at, &Rfc3339)
}
