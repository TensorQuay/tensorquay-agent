//! Who may add, change or remove a channel's member (ADR-0014 point 4, GW-I-475).
use super::store::{self, Listed, MemberId};
use crate::{GatewayError, auth::User};
use tqa_types::ChannelRole;

/// Whether `user` may add, change or remove `member` (ADR-0014 point 4): the channel's owner any member; a
/// conversation's owner their own conversation, when they own or belong to the channel, never as `lead`, and one who reads
/// only never with a role that may more than theirs (GW-I-475); a user themselves only to leave. The channel's owner may give
/// a reader's agent any role, on purpose (decided on 25 Dec 2026); saying again the role it has is no change.
pub(super) async fn may_manage(
    connection: &mut sqlx::PgConnection,
    (seen, user): (&Listed, &User),
    member: MemberId,
    role: Option<ChannelRole>,
) -> Result<(), GatewayError> {
    if seen.channel.owner_id == user.id {
        return Ok(());
    }
    match member {
        MemberId::Conversation(conversation)
            if seen.role.is_some() && role != Some(ChannelRole::Lead) =>
        {
            let owner = store::conversation_owner(connection, conversation).await?;
            if owner == Some(user.id) {
                let more = seen.role.is_some_and(|own| !own.may_post())
                    && role.is_some_and(ChannelRole::may_post);
                if more && store::role(connection, seen.channel.id, member).await? != role {
                    return Err(GatewayError::Denied("observer"));
                }
                return Ok(());
            }
        }
        MemberId::User(id) if id == user.id && role.is_none() => return Ok(()),
        _ => {}
    }
    Err(GatewayError::Denied("not_owner"))
}
