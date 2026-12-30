//! What the person left out of their task (ADR-0048), as the gateway keeps it: `conversations.left_out`. Once a task has had
//! a choice, every turn carries the whole list, whoever starts it; the runtime journals only a changed one (GW-I-580).
use crate::{GatewayError, conversations::left_out::chosen};
use sqlx::PgConnection;
use tqa_types::ClientFrame;
use uuid::Uuid;

/// Whether only a runtime at revision 19 may be given a message of this task: a part is left out, or the journal holds a
/// choice, an event that an older one doesn't know, also when everything was brought back since. A choice taken back
/// before any turn carried it never reached the journal.
///
/// # Errors
/// As [`chosen`].
pub(super) async fn stands(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<bool, GatewayError> {
    match chosen(connection, conversation).await? {
        None => Ok(false),
        Some(parts) if !parts.is_empty() => Ok(true),
        Some(_) => Ok(sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM events WHERE conversation_id = $1 \
             AND frame->'event'->>'type' = 'history.left_out') AS \"journaled!\"",
            conversation
        )
        .fetch_one(connection)
        .await?),
    }
}

/// Puts the choice on a turn about to go to a runtime of `revision`; `false` when that runtime must not be given the turn.
///
/// # Errors
/// As [`chosen`].
pub(super) async fn carry(
    connection: &mut PgConnection,
    conversation: Uuid,
    revision: u16,
    turn: &mut ClientFrame,
) -> Result<bool, GatewayError> {
    if revision < tqa_types::LEFT_OUT_REVISION {
        // Without the field: it couldn't read it, and there is nothing it would have to leave out.
        return Ok(!stands(connection, conversation).await?);
    }
    if let ClientFrame::UserMessage { left_out, .. } = turn {
        *left_out = chosen(connection, conversation).await?;
    }
    Ok(true)
}
