//! Who sees a channel and who belongs to it (ADR-0014 points 4 and 5).
use super::{Channel, MemberId, db_seq, kind_text, role_of, rule_of};
use crate::GatewayError;
use sqlx::PgConnection;
use tqa_types::{Author, ChannelRole};
use uuid::Uuid;

/// A channel as a caller sees it: its settings, its owner's name, its size, and the caller's role (none for an
/// administrator or a member conversation's owner who isn't a member).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub channel: Channel,
    pub owner_name: String,
    pub member_count: i64,
    pub role: Option<ChannelRole>,
    /// Proposals not yet decided (GW-I-400).
    pub open_votes: i64,
    /// To-dos whose places aren't all taken by members whose latest report is completed (GW-I-400); one for every voting
    /// member, while someone who votes now has no such report (GW-I-474).
    pub todos_open: i64,
}

/// The channels `user` may see (ADR-0014 point 5): those they own or belong to, those a conversation of theirs
/// belongs to, and every channel for an administrator; newest activity first. `only` narrows it to one channel.
///
/// # Errors
/// Storage failure.
pub(crate) async fn listed(
    connection: &mut PgConnection,
    (user, admin): (Uuid, bool),
    only: Option<Uuid>,
    limit: i64,
) -> Result<Vec<Listed>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT c.id, c.owner_id, c.name, c.purpose, c.rule, c.state, c.last_seq, c.created_at, c.ended_at, \
         o.email::text AS \"owner_name!\", \
         (SELECT count(*) FROM channel_members m WHERE m.channel_id = c.id) AS \"member_count!\", \
         (SELECT m.role FROM channel_members m WHERE m.channel_id = c.id AND m.user_id = $1) AS role, \
         (SELECT count(*) FROM channel_messages p WHERE p.channel_id = c.id AND p.type = 'proposal' \
           AND NOT EXISTS (SELECT 1 FROM channel_messages d WHERE d.channel_id = c.id AND d.type = 'decision' \
                           AND d.proposal_seq = p.seq)) AS \"open_votes!\", \
         (SELECT count(*) FROM channel_messages t WHERE t.channel_id = c.id AND t.type = 'task' \
           AND CASE WHEN t.body->'claims' IS NULL OR jsonb_typeof(t.body->'claims') = 'number' \
             THEN (SELECT count(*) FROM (SELECT DISTINCT ON (r.author_kind, r.author_id) r.body->>'status' AS status \
                    FROM channel_messages r WHERE r.channel_id = c.id AND r.type = 'report' AND r.task_seq = t.seq \
                    ORDER BY r.author_kind, r.author_id, r.seq DESC) latest WHERE latest.status = 'completed') \
               < COALESCE((t.body->>'claims')::bigint, 1) \
             ELSE EXISTS (SELECT 1 FROM channel_members v WHERE v.channel_id = c.id AND v.role IN ('lead', 'member') \
               AND (SELECT r.body->>'status' FROM channel_messages r WHERE r.channel_id = c.id AND r.type = 'report' \
                      AND r.task_seq = t.seq AND r.author_id = COALESCE(v.user_id, v.conversation_id)::text \
                    ORDER BY r.seq DESC LIMIT 1) IS DISTINCT FROM 'completed') END) AS \"todos_open!\" \
         FROM channels c JOIN users o ON o.id = c.owner_id \
         WHERE c.kind = 'channel' AND ($3::uuid IS NULL OR c.id = $3) AND ($2 OR c.owner_id = $1 \
           OR EXISTS (SELECT 1 FROM channel_members m WHERE m.channel_id = c.id AND m.user_id = $1) \
           OR EXISTS (SELECT 1 FROM channel_members m JOIN conversations v ON v.id = m.conversation_id \
                      WHERE m.channel_id = c.id AND v.owner_id = $1)) \
         ORDER BY COALESCE((SELECT max(x.created_at) FROM channel_messages x WHERE x.channel_id = c.id), c.created_at) DESC, \
           c.id DESC LIMIT $4",
        user,
        admin,
        only,
        limit
    )
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(Listed {
                channel: Channel {
                    id: row.id,
                    owner_id: row.owner_id,
                    name: row.name,
                    purpose: row.purpose,
                    rule: rule_of(&row.rule)?,
                    ended: row.state == "ended",
                    last_seq: row.last_seq,
                    created_at: row.created_at,
                    ended_at: row.ended_at,
                },
                owner_name: row.owner_name,
                member_count: row.member_count,
                role: row.role.as_deref().map(role_of).transpose()?,
                open_votes: row.open_votes,
                todos_open: row.todos_open,
            })
        })
        .collect()
}

/// One channel as `user` sees it.
///
/// # Errors
/// `404` when it doesn't exist or `user` may not see it; storage failure.
pub(crate) async fn visible(
    connection: &mut PgConnection,
    (user, admin): (Uuid, bool),
    channel: Uuid,
) -> Result<Listed, GatewayError> {
    listed(connection, (user, admin), Some(channel), 1)
        .await?
        .pop()
        .ok_or(GatewayError::NotFound)
}

/// Holds the channel's row until the caller's transaction ends, as every write to a channel does. Taken before asking
/// who may write: whoever is being removed in this moment is out by the answer (GW-I-463).
///
/// # Errors
/// `404` for an unknown channel, storage failure.
pub(crate) async fn lock(connection: &mut PgConnection, channel: Uuid) -> Result<(), GatewayError> {
    sqlx::query_scalar!("SELECT id FROM channels WHERE id = $1 FOR UPDATE", channel)
        .fetch_optional(connection)
        .await?
        .ok_or(GatewayError::NotFound)?;
    Ok(())
}

/// An agent member's run as the lifecycle projection sees it (ADR-0016), as the conversation page reads it: a run that
/// started and never ended (a crash) reads `running` there too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunStatus {
    /// No run has started.
    Idle,
    /// The latest run started or resumed and has not ended.
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl RunStatus {
    /// From the latest lifecycle event. A run that parked for an approval before ADR-0035 ended with it.
    pub(crate) fn of(latest: Option<&str>) -> Self {
        match latest {
            None => Self::Idle,
            Some("run.completed") => Self::Completed,
            Some("run.cancelled") => Self::Cancelled,
            Some("run.started" | "run.resumed") => Self::Running,
            // `run.failed`, and a run parked for an approval before ADR-0035, which ended with it.
            Some(_) => Self::Failed,
        }
    }
}

/// A member as listed: a user by email, a conversation by its agent profile's display name and its owner's email.
/// A conversation's title is shown only to its owner and administrators; its run status to everyone who sees the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MemberView {
    pub id: MemberId,
    pub name: String,
    pub owner_name: Option<String>,
    pub title: Option<String>,
    pub role: ChannelRole,
    pub added_at: time::OffsetDateTime,
    /// A conversation's; never a user's.
    pub run_status: Option<RunStatus>,
    /// Whether the viewer may open a conversation member's task page: its owner, or an administrator (the private
    /// view); never set for a user.
    pub can_open: Option<bool>,
    /// Whether an agent member has a name in the channel (A12); never set for a user.
    pub named: Option<bool>,
}

/// The channel's members, in the order they were added.
///
/// # Errors
/// Storage failure.
pub(crate) async fn members(
    connection: &mut PgConnection,
    channel: Uuid,
    (viewer, admin): (Uuid, bool),
) -> Result<Vec<MemberView>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT m.user_id, m.conversation_id, m.role, m.added_at, u.email::text AS user_email, v.title AS \"title?\", \
         v.owner_id AS \"conversation_owner?\", ou.email::text AS conversation_owner_email, \
         COALESCE(v.profile->>'display_name', v.profile->>'name') AS profile_name, \
         m.name AS \"member_name?\", latest.lifecycle AS \"latest?\" \
         FROM channel_members m LEFT JOIN users u ON u.id = m.user_id \
         LEFT JOIN conversations v ON v.id = m.conversation_id LEFT JOIN users ou ON ou.id = v.owner_id \
         LEFT JOIN LATERAL (SELECT e.lifecycle FROM events e WHERE e.conversation_id = m.conversation_id \
                            AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1) latest ON true \
         WHERE m.channel_id = $1 ORDER BY m.added_at, m.user_id, m.conversation_id",
        channel
    )
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .map(|row| {
            let role = role_of(&row.role)?;
            match (row.user_id, row.conversation_id) {
                (Some(user), None) => Ok(MemberView {
                    id: MemberId::User(user),
                    name: row.user_email.unwrap_or_default(),
                    owner_name: None,
                    title: None,
                    role,
                    added_at: row.added_at,
                    run_status: None,
                    can_open: None,
                    named: None,
                }),
                (None, Some(conversation)) => {
                    let named = row.member_name.is_some();
                    Ok(MemberView {
                        id: MemberId::Conversation(conversation),
                        // Its name in the channel, which its owner chose to show; one added before names had none.
                        name: row
                            .member_name
                            .or(row.profile_name)
                            .unwrap_or_else(|| "Agent".into()),
                        owner_name: row.conversation_owner_email,
                        // Titles are content (SEC-044): its owner's only, never an administrator's.
                        title: row.title.filter(|_| row.conversation_owner == Some(viewer)),
                        role,
                        added_at: row.added_at,
                        run_status: Some(RunStatus::of(row.latest.as_deref())),
                        can_open: Some(admin || row.conversation_owner == Some(viewer)),
                        named: Some(named),
                    })
                }
                _ => Err(GatewayError::StoreUnavailable),
            }
        })
        .collect()
}

/// What a member's removal, or being made an observer, changed, for after the commit.
#[derive(Debug, Default)]
pub(crate) struct Removed {
    /// The tasks a queued wake of this channel was withdrawn from.
    pub unqueued: Vec<Uuid>,
    /// The last notice of a place given back, if there was one.
    pub last: Option<u64>,
}

/// Removes a member, a person with the agents of theirs in the channel: an agent reads for its person (GW-I-463). The
/// channel's owner may stop being a member and keeps the channel, so their agents stay. With them go what wakes their
/// agents had queued from here, and their places on to-dos they haven't reported on. `None` when there was no such
/// member.
///
/// Locked as a claim or a post is: the channel's row first. Runs in the caller's transaction.
///
/// # Errors
/// Storage failure.
pub(crate) async fn remove_member(
    connection: &mut PgConnection,
    channel: Uuid,
    member: MemberId,
) -> Result<Option<Removed>, GatewayError> {
    let found = sqlx::query!(
        "SELECT owner_id, state FROM channels WHERE id = $1 FOR UPDATE",
        channel
    )
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(GatewayError::NotFound)?;
    let (user, conversation) = match member {
        MemberId::User(id) => (Some(id), None),
        MemberId::Conversation(id) => (None, Some(id)),
    };
    let removed = sqlx::query!(
        "DELETE FROM channel_members WHERE channel_id = $1 \
         AND user_id IS NOT DISTINCT FROM $2 AND conversation_id IS NOT DISTINCT FROM $3",
        channel,
        user,
        conversation
    )
    .execute(&mut *connection)
    .await?
    .rows_affected();
    if removed == 0 {
        return Ok(None);
    }
    let agents = match member {
        MemberId::Conversation(id) => vec![id],
        MemberId::User(id) if id == found.owner_id => Vec::new(),
        MemberId::User(id) => {
            sqlx::query_scalar!(
                "DELETE FROM channel_members m USING conversations c WHERE m.channel_id = $1 \
                 AND c.id = m.conversation_id AND c.owner_id = $2 RETURNING c.id",
                channel,
                id
            )
            .fetch_all(&mut *connection)
            .await?
        }
    };
    let unqueued = crate::channels::wake::withdraw(connection, channel, Some(&agents)).await?;
    // An ended channel takes no notice, and its places are nobody's to take.
    let last = if found.state == "open" {
        super::claims::free_places(connection, channel, (user, &agents)).await?
    } else {
        None
    };
    Ok(Some(Removed { unqueued, last }))
}

/// Makes observers of `person`'s agents in the channel that weren't, and answers which; none when the channel is theirs
/// (GW-I-475). Its row is held.
///
/// # Errors
/// Storage failure.
pub(super) async fn lower_agents(
    connection: &mut PgConnection,
    channel: Uuid,
    person: Uuid,
) -> Result<Vec<Uuid>, GatewayError> {
    Ok(sqlx::query_scalar!(
        "UPDATE channel_members m SET role = 'observer' FROM conversations c, channels h WHERE m.channel_id = $1 \
         AND h.id = m.channel_id AND h.owner_id <> $2 AND c.id = m.conversation_id AND c.owner_id = $2 \
         AND m.role <> 'observer' RETURNING c.id",
        channel,
        person
    )
    .fetch_all(connection)
    .await?)
}

/// Ends an open channel; ending an ended one changes nothing. Answers the tasks whose queued wake from it is withdrawn
/// (GW-I-463).
///
/// # Errors
/// Storage failure.
pub(crate) async fn end(
    connection: &mut PgConnection,
    channel: Uuid,
) -> Result<Vec<Uuid>, GatewayError> {
    sqlx::query!(
        "UPDATE channels SET state = 'ended', ended_at = CURRENT_TIMESTAMP WHERE id = $1 AND state = 'open'",
        channel
    )
    .execute(&mut *connection)
    .await?;
    crate::channels::wake::withdraw(connection, channel, None).await
}

/// Deletes a channel with its members, messages and claims. Answers as [`end`].
///
/// # Errors
/// `404` when it is gone already, storage failure.
pub(crate) async fn delete(
    connection: &mut PgConnection,
    channel: Uuid,
) -> Result<Vec<Uuid>, GatewayError> {
    // The channel's row first, as a removal takes it, then the wakes, whose own record goes with the channel.
    lock(connection, channel).await?;
    let unqueued = crate::channels::wake::withdraw(connection, channel, None).await?;
    // Its marked messages in their order, as `wake::forget` takes them; the cascade has none of its own (GW-I-444).
    sqlx::query!(
        "SELECT seq FROM channel_messages WHERE channel_id = $1 AND wakes <> '{}' ORDER BY seq FOR UPDATE",
        channel
    )
    .fetch_all(&mut *connection)
    .await?;
    sqlx::query!("DELETE FROM channels WHERE id = $1", channel)
        .execute(connection)
        .await?;
    Ok(unqueued)
}

/// Whether `author` holds a claim on the task.
///
/// # Errors
/// Storage failure.
pub(crate) async fn is_claimant(
    connection: &mut PgConnection,
    channel: Uuid,
    task: u64,
    author: &Author,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM channel_claims WHERE channel_id = $1 AND task_seq = $2 \
         AND claimant_kind = $3 AND claimant_id = $4) AS \"claimed!\"",
        channel,
        db_seq(task)?,
        kind_text(author.kind),
        author.id
    )
    .fetch_one(connection)
    .await?)
}

/// A conversation's owner, when it exists.
///
/// # Errors
/// Storage failure.
pub(crate) async fn conversation_owner(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<Option<Uuid>, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT owner_id FROM conversations WHERE id = $1",
        conversation
    )
    .fetch_optional(connection)
    .await?)
}

/// The channels `conversation` belongs to, with its role, oldest membership first.
///
/// # Errors
/// Storage failure.
pub(crate) async fn memberships(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<Vec<(Channel, ChannelRole)>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT c.id, c.owner_id, c.name, c.purpose, c.rule, c.state, c.last_seq, c.created_at, c.ended_at, m.role \
         FROM channel_members m JOIN channels c ON c.id = m.channel_id \
         WHERE m.conversation_id = $1 ORDER BY m.added_at, c.id",
        conversation
    )
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok((
                Channel {
                    id: row.id,
                    owner_id: row.owner_id,
                    name: row.name,
                    purpose: row.purpose,
                    rule: rule_of(&row.rule)?,
                    ended: row.state == "ended",
                    last_seq: row.last_seq,
                    created_at: row.created_at,
                    ended_at: row.ended_at,
                },
                role_of(&row.role)?,
            ))
        })
        .collect()
}

/// A conversation's owner and its agent's display name (the profile's display name or name), when it exists.
///
/// # Errors
/// Storage failure.
pub(crate) async fn conversation_author(
    connection: &mut PgConnection,
    conversation: Uuid,
) -> Result<Option<(Uuid, Option<String>)>, GatewayError> {
    Ok(sqlx::query!(
        "SELECT owner_id, COALESCE(profile->>'display_name', profile->>'name') AS name FROM conversations WHERE id = $1",
        conversation
    )
    .fetch_optional(connection)
    .await?
    .map(|row| (row.owner_id, row.name)))
}

/// Whether the channel exists.
///
/// # Errors
/// Storage failure.
pub(crate) async fn exists(
    connection: &mut PgConnection,
    channel: Uuid,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM channels WHERE id = $1) AS \"exists!\"",
        channel
    )
    .fetch_one(connection)
    .await?)
}

/// The most a member's name may have, in characters.
pub(crate) const MAX_MEMBER_NAME: usize = 80;

/// A member's name as given, checked: 1 to 80 characters, no control characters, trimmed.
///
/// # Errors
/// `400` on the `name` field.
pub(crate) fn member_name(name: &str) -> Result<String, GatewayError> {
    let name = name.trim();
    let refused = |said: &str| GatewayError::ParameterRefused {
        field: "name",
        said: said.to_owned(),
    };
    if name.is_empty() {
        return Err(refused("A member's name can't be empty."));
    }
    if name.chars().count() > MAX_MEMBER_NAME {
        return Err(refused("A member's name has at most 80 characters."));
    }
    if name.chars().any(char::is_control) {
        return Err(refused("A member's name can't hold control characters."));
    }
    Ok(name.to_owned())
}

/// Names an agent member in the channel; another member of it already named so, without regard to case, refuses.
///
/// # Errors
/// `409 member_name_taken`, storage failure.
pub(crate) async fn set_member_name(
    connection: &mut PgConnection,
    channel: Uuid,
    conversation: Uuid,
    name: &str,
) -> Result<(), GatewayError> {
    let taken = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM channel_members WHERE channel_id = $1 AND lower(name) = lower($3) \
         AND conversation_id IS DISTINCT FROM $2) AS \"taken!\"",
        channel,
        conversation,
        name
    )
    .fetch_one(&mut *connection)
    .await?;
    if taken {
        return Err(GatewayError::ConflictSaid {
            code: "member_name_taken",
            said: format!(
                "Another member of this channel is already named {name}; choose another name."
            ),
        });
    }
    // The caller holds the channel's row; a name taken in between anyway (another path, a manual change) is still the
    // worded refusal, never a constraint error (the second review of #153).
    match sqlx::query!(
        "UPDATE channel_members SET name = $3 WHERE channel_id = $1 AND conversation_id = $2",
        channel,
        conversation,
        name
    )
    .execute(connection)
    .await
    {
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("23505") => {
            Err(GatewayError::ConflictSaid {
                code: "member_name_taken",
                said: format!(
                    "Another member of this channel is already named {name}; choose another name."
                ),
            })
        }
        other => other.map(|_| ()).map_err(Into::into),
    }
}

/// Whether `conversation` is already a member of `channel`.
///
/// # Errors
/// Storage failure.
pub(crate) async fn is_member(
    connection: &mut PgConnection,
    channel: Uuid,
    conversation: Uuid,
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM channel_members WHERE channel_id = $1 AND conversation_id = $2) AS \"member!\"",
        channel,
        conversation
    )
    .fetch_one(connection)
    .await?)
}

/// An agent member's name in the channel, if it has one.
///
/// # Errors
/// Storage failure.
pub(crate) async fn name_in(
    connection: &mut PgConnection,
    channel: Uuid,
    conversation: Uuid,
) -> Result<Option<String>, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT name FROM channel_members WHERE channel_id = $1 AND conversation_id = $2",
        channel,
        conversation
    )
    .fetch_optional(connection)
    .await?
    .flatten())
}

/// `base`, or `base 2`, `base 3` and on: the first no other member of the channel has, without regard to case (a
/// default name never clashes; a chosen one does).
///
/// # Errors
/// Storage failure.
pub(crate) async fn free_name(
    connection: &mut PgConnection,
    channel: Uuid,
    conversation: Uuid,
    base: &str,
) -> Result<String, GatewayError> {
    let taken: Vec<String> = sqlx::query_scalar!(
        "SELECT lower(name) AS \"name!\" FROM channel_members WHERE channel_id = $1 AND name IS NOT NULL \
         AND conversation_id IS DISTINCT FROM $2",
        channel,
        conversation
    )
    .fetch_all(connection)
    .await?;
    let mut candidate = base.to_owned();
    let mut number = 1;
    while taken.contains(&candidate.to_lowercase()) {
        number += 1;
        let suffix = format!(" {number}");
        let kept: String = base
            .chars()
            .take(MAX_MEMBER_NAME - suffix.chars().count())
            .collect();
        candidate = format!("{kept}{suffix}");
    }
    Ok(candidate)
}
