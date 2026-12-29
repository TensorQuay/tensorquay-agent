//! Other tasks' messages that wait when their task's environment is given up on (ADR-0042 section 9): each fails, as
//! everything that waits does, and its sender is told. A failed turn never goes later: told is over, not told stays.
use super::SandboxManager;
use crate::task_messages::{Undelivered, Untold, Why, is_undelivered};
use tqa_types::{ClientFrame, ConversationId, TurnOrigin};
use uuid::Uuid;

/// Whether a person typed the stored turn; one that can't be read counts as theirs, as it always did.
pub(super) fn typed(frame: Option<&[u8]>) -> bool {
    super::held::part(frame).map_or(true, |part| !part.alone())
}

/// The turn under `key` that waited in `target`, if it is another task's message, for its sender to be told; a notice's
/// sender is the gateway, which nobody has to tell.
pub(crate) fn message(
    target: &ConversationId,
    (key, person): (&str, Uuid),
    frame: Option<&[u8]>,
    why: Why,
) -> Option<Undelivered> {
    let Ok(ClientFrame::UserMessage {
        text,
        origin: Some(origin),
        ..
    }) = ClientFrame::parse(frame?)
    else {
        return None;
    };
    let TurnOrigin::Task { task, hop, .. } = *origin else {
        return None;
    };
    (!is_undelivered(key)).then(|| Undelivered {
        key: key.to_owned(),
        person,
        sender: task,
        target: target.clone(),
        hop,
        text,
        why,
    })
}

/// [`message`] for a turn of `task`, whose environment is given up on.
///
/// # Errors
/// A task's id that is none, which the store never holds.
pub(super) fn not_started(
    task: Uuid,
    turn: (&str, Uuid),
    frame: Option<&[u8]>,
) -> Result<Option<Undelivered>, crate::GatewayError> {
    let id = task
        .to_string()
        .parse()
        .map_err(|_| crate::GatewayError::StoreUnavailable)?;
    Ok(message(&id, turn, frame, Why::NotStarted))
}

impl SandboxManager {
    /// Hands messages that get no answer to the gateway, which tells their senders: the manager stores no turn of its own.
    pub(super) fn tell_senders(&self, id: &ConversationId, untold: Vec<Undelivered>) {
        for message in untold {
            if self
                .services
                .undelivered
                .send(Untold::Message(message))
                .is_err()
            {
                tracing::warn!(conversation_id = %id, "a task message's sender couldn't be told that no answer comes");
            }
        }
    }
}

#[cfg(test)]
#[path = "unsent_tests.rs"]
mod tests;
