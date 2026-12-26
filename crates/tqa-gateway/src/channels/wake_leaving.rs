//! The wakes that go with a membership or a channel (GW-I-463): withdrawn as the agent leaves or the channel ends, and
//! asked about once more when a turn is claimed.
use super::KEY;
use crate::{GatewayError, app::State};
use sqlx::PgConnection;
use std::sync::Arc;
use tqa_types::{ChannelWake, ConversationId};
use uuid::Uuid;

/// Withdraws the wakes of `channel` that are still queued: those of its `members`, or all of them when the channel goes
/// (GW-I-463). Deleted, never kept as cancelled: a wake's key stays the same until the agent reads, so a kept one would
/// silence the next post's after the agent is added again. One stored in the same moment is withdrawn when its turn is
/// claimed. Answers the tasks they waited for.
///
/// # Errors
/// Storage failure.
pub(crate) async fn withdraw(
    connection: &mut PgConnection,
    channel: Uuid,
    members: Option<&[Uuid]>,
) -> Result<Vec<Uuid>, GatewayError> {
    let prefix = format!("{KEY}{}:", channel.simple());
    Ok(sqlx::query_scalar!(
        "WITH queued AS (SELECT i.key, i.user_id FROM idempotency i WHERE i.execution_status = 'queued' \
           AND starts_with(i.key, $2) AND i.conversation_id IN (SELECT w.conversation_id FROM channel_wakes w \
             WHERE w.channel_id = $1 AND NOT w.started) \
           AND ($3::uuid[] IS NULL OR i.conversation_id = ANY($3)) \
           ORDER BY i.conversation_id, i.ordinal FOR UPDATE OF i) \
         DELETE FROM idempotency i USING queued q WHERE i.key = q.key AND i.user_id = q.user_id \
         RETURNING i.conversation_id AS \"conversation!\"",
        channel,
        prefix,
        members
    )
    .fetch_all(&mut *connection)
    .await?)
}

/// The channels `agent` may still be woken from: open ones it is a member of and doesn't only read.
async fn here(connection: &mut PgConnection, agent: Uuid) -> Result<Vec<Uuid>, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT m.channel_id FROM channel_members m JOIN channels c ON c.id = m.channel_id \
         WHERE m.conversation_id = $1 AND c.state = 'open' AND m.role <> 'observer'",
        agent
    )
    .fetch_all(&mut *connection)
    .await?)
}

/// For each of `agent`'s waiting turns, whether it is the wake of a channel that the agent isn't in any more or only reads
/// now, or that has ended: one stored while the agent was being taken out, or put back to the queue after it. Nothing is asked when
/// no turn is a wake.
///
/// # Errors
/// Storage failure.
pub(crate) async fn gone(
    connection: &mut PgConnection,
    agent: Uuid,
    wakes: &[Option<&ChannelWake>],
) -> Result<Vec<bool>, GatewayError> {
    if wakes.iter().all(Option::is_none) {
        return Ok(vec![false; wakes.len()]);
    }
    let here: Vec<String> = here(connection, agent)
        .await?
        .iter()
        .map(Uuid::to_string)
        .collect();
    Ok(wakes
        .iter()
        .map(|wake| {
            wake.is_some_and(|wake| !here.iter().any(|channel| channel == wake.channel.as_str()))
        })
        .collect())
}

/// After the commit of [`withdraw`]: each task that waited leaves the queue on its open pages, as a cancel does. In the
/// background, so the answer to whoever took the agent out doesn't wait for it; a failed notice is logged.
pub(crate) fn withdrawn(state: &Arc<State>, tasks: Vec<Uuid>) {
    if tasks.is_empty() {
        return;
    }
    let owned = state.clone();
    state.tasks.spawn(async move {
        for task in tasks {
            let Ok(id) = task.to_string().parse::<ConversationId>() else {
                continue;
            };
            if let Err(error) = owned.manager.withdrawn(&id).await {
                tracing::warn!(conversation_id = %id, code = error.code(), "slot queue notice not delivered");
            }
            if let Err(error) =
                crate::actions::held::publish(&owned.pool, &owned.events, &id, None).await
            {
                tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
            }
        }
    });
}
