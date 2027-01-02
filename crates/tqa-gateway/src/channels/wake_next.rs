//! What a channel's agent is woken for next, for its own page (GW-I-635).
use super::{budget_of, unread_by, wake_hop};
use crate::{GatewayError, app::State, woken_again::Unread};
use uuid::Uuid;

/// What waits unread for `task` in each channel that would wake it: none where the budget is spent, where the agents'
/// chain has reached its end, where its runtime is too old, or where it may not run. A channel's hourly bound isn't looked
/// at, so a wake may come later than its page says, never earlier.
///
/// # Errors
/// Storage failure.
pub(crate) async fn unread(state: &State, task: Uuid) -> Result<Vec<Unread>, GatewayError> {
    let channels = sqlx::query_scalar!(
        "SELECT channel_id FROM channel_members WHERE conversation_id = $1",
        task
    )
    .fetch_all(&state.pool)
    .await?;
    let mut unread = Vec::new();
    for channel in channels {
        let (due, refused) = unread_by(state, Some(channel)).await?;
        unread.extend(
            due.into_iter()
                .filter(|due| due.member == task && !refused.contains(&task))
                .filter(|due| due.spent < budget_of(state, due.budget))
                .filter(|due| wake_hop(&[due.hop]).is_some())
                .filter(|due| {
                    due.revision.is_none_or(|revision| {
                        revision >= i32::from(tqa_types::CHANNEL_WAKE_REVISION)
                    })
                })
                .map(|due| Unread::Channel {
                    channel: due.channel,
                    after: due.read_seq,
                }),
        );
    }
    Ok(unread)
}

/// The keys of the wakes that the channels' pass would send `task` now.
///
/// # Errors
/// Storage failure.
pub(crate) async fn keys(state: &State, task: Uuid) -> Result<Vec<String>, GatewayError> {
    let channels = sqlx::query_scalar!(
        "SELECT channel_id FROM channel_members WHERE conversation_id = $1",
        task
    )
    .fetch_all(&state.pool)
    .await?;
    let mut keys = Vec::new();
    for channel in channels {
        let (due, refused) = unread_by(state, Some(channel)).await?;
        keys.extend(
            due.into_iter()
                .filter(|due| due.member == task && !refused.contains(&task))
                .map(|due| super::key(due.channel, due.member, due.read_seq, due.failed)),
        );
    }
    Ok(keys)
}
