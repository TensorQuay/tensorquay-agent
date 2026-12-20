//! Claims on tasks, up to each task's limit, and the task board (ADR-0014 point 8).
use super::{append_body, db_seq, kind_of, kind_text, read, seq_of};
use crate::{GatewayError, channels::decide::Voter};
use sqlx::PgConnection;
use tqa_types::{
    Author, AuthorKind, ChannelFilter, ChannelMessage, ChannelNoticeKind, ClaimLimit, MessageBody,
    ReportStatus,
};
use uuid::Uuid;

/// What a claim did: a new claim, or the claimant's existing one (a retry).
#[derive(Debug)]
pub(crate) enum Claimed {
    New(ChannelMessage),
    Held(ChannelMessage),
}

/// Claims task `task` for `author`, atomically up to the task's limit (ADR-0014 point 8): the channel row is locked
/// as for a post, so claims and posts to one channel are serialized. A claimant who holds a claim gets it back. Runs
/// in the caller's transaction.
///
/// # Errors
/// `404` (the channel or the seq), `409 channel_ended`, `429 channel_rate`, `not_a_task`, `one_at_a_time` (an agent
/// holding an unreported claim on another to-do) or `already_claimed`, storage failure.
pub(crate) async fn claim(
    connection: &mut PgConnection,
    channel: Uuid,
    task: u64,
    author: &Author,
) -> Result<Claimed, GatewayError> {
    let state = sqlx::query_scalar!(
        "SELECT state FROM channels WHERE id = $1 FOR UPDATE",
        channel
    )
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(GatewayError::NotFound)?;
    if state == "ended" {
        return Err(GatewayError::Conflict("channel_ended"));
    }
    let task_row = sqlx::query!(
        "SELECT type, body FROM channel_messages WHERE channel_id = $1 AND seq = $2",
        channel,
        db_seq(task)?
    )
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(GatewayError::NotFound)?;
    let MessageBody::Task { claims, .. } =
        serde_json::from_value(task_row.body).map_err(|_| GatewayError::StoreUnavailable)?
    else {
        return Err(GatewayError::Conflict("not_a_task"));
    };
    let held = sqlx::query_scalar!(
        "SELECT claim_seq FROM channel_claims WHERE channel_id = $1 AND task_seq = $2 AND claimant_kind = $3 \
         AND claimant_id = $4",
        channel,
        db_seq(task)?,
        kind_text(author.kind),
        author.id
    )
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(seq) = held {
        return message(connection, channel, seq_of(seq)?)
            .await
            .map(Claimed::Held);
    }
    one_at_a_time(connection, channel, task, author).await?;
    let voters = super::voters(connection, channel).await?;
    let claimants = sqlx::query!(
        "SELECT claimant_kind, claimant_id FROM channel_claims WHERE channel_id = $1 AND task_seq = $2",
        channel,
        db_seq(task)?
    )
    .fetch_all(&mut *connection)
    .await?;
    let others = claimants
        .iter()
        .filter(|one| !votes(&voters, &one.claimant_kind, &one.claimant_id))
        .count();
    if claimants.len() >= places(claims, &voters, others) as usize {
        return Err(GatewayError::Conflict("already_claimed"));
    }
    let stored = append_body(
        connection,
        channel,
        author,
        (None, &MessageBody::Claim { task_seq: task }),
    )
    .await?;
    sqlx::query!(
        "INSERT INTO channel_claims (channel_id, task_seq, claimant_kind, claimant_id, claim_seq) VALUES ($1, $2, $3, $4, $5)",
        channel,
        db_seq(task)?,
        kind_text(author.kind),
        author.id,
        db_seq(stored.seq)?
    )
    .execute(connection)
    .await?;
    Ok(Claimed::New(stored))
}

/// Whether this claimant is one of the channel's `voters`.
fn votes(voters: &[Voter], kind: &str, id: &str) -> bool {
    voters
        .iter()
        .any(|voter| voter.key.0 == kind && voter.key.1 == id)
}

/// How many places a to-do has. One for every voting member has those of whoever votes now, beside the claims of `others`
/// who don't vote: someone who reported and then left, or was made an observer, takes nobody else's place (GW-I-474).
fn places(claims: ClaimLimit, voters: &[Voter], others: usize) -> u32 {
    claims.of(u32::try_from(voters.len() + others).unwrap_or(u32::MAX))
}

/// Gives back `author`'s place on task `task` before they report on it (18.3.0, GW-I-401): the claim goes, the place is
/// free again, and a gateway notice says who gave it back and wakes the channel's agents as a new to-do does
/// (`wake::mark`). Locked as a claim is. Runs in the caller's transaction; the notice is returned.
///
/// # Errors
/// `404` (the channel or the seq), `409 channel_ended`, `not_a_task` or `already_reported`, `403 not_claimant` (no
/// place held), `429 channel_rate`, storage failure.
pub(crate) async fn give_back(
    connection: &mut PgConnection,
    channel: Uuid,
    task: u64,
    (author, name): (&Author, &str),
) -> Result<ChannelMessage, GatewayError> {
    let state = sqlx::query_scalar!(
        "SELECT state FROM channels WHERE id = $1 FOR UPDATE",
        channel
    )
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(GatewayError::NotFound)?;
    if state == "ended" {
        return Err(GatewayError::Conflict("channel_ended"));
    }
    // A give-back writes a message, as a claim does: within the channel's day (ADR-0014).
    super::within_the_day(connection, channel).await?;
    let kind = sqlx::query_scalar!(
        "SELECT type FROM channel_messages WHERE channel_id = $1 AND seq = $2",
        channel,
        db_seq(task)?
    )
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(GatewayError::NotFound)?;
    if kind != "task" {
        return Err(GatewayError::Conflict("not_a_task"));
    }
    let reported = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM channel_messages WHERE channel_id = $1 AND task_seq = $2 AND type = 'report' \
         AND author_kind = $3 AND author_id = $4) AS \"reported!\"",
        channel,
        db_seq(task)?,
        kind_text(author.kind),
        author.id
    )
    .fetch_one(&mut *connection)
    .await?;
    if reported {
        return Err(GatewayError::Conflict("already_reported"));
    }
    let removed = sqlx::query!(
        "DELETE FROM channel_claims WHERE channel_id = $1 AND task_seq = $2 AND claimant_kind = $3 AND claimant_id = $4",
        channel,
        db_seq(task)?,
        kind_text(author.kind),
        author.id
    )
    .execute(&mut *connection)
    .await?;
    if removed.rows_affected() == 0 {
        return Err(GatewayError::Denied("not_claimant"));
    }
    free(connection, channel, task, (&author.id, name)).await
}

/// The gateway's notice that a place on to-do `task` is free again: `id` held it, named `name`.
async fn free(
    connection: &mut PgConnection,
    channel: Uuid,
    task: u64,
    (id, name): (&str, &str),
) -> Result<ChannelMessage, GatewayError> {
    append_body(
        connection,
        channel,
        &super::gateway_author(),
        (
            None,
            &MessageBody::Notice {
                kind: ChannelNoticeKind::PlaceGivenBack,
                member: Some(name.to_owned()),
                // The member's id, so the board's replay of the log removes this place (`tasks`).
                member_id: Some(id.to_owned()),
                code: None,
                refusal: None,
                resets_at: None,
                task_seq: Some(task),
                text: format!("{name} gave back their place on to-do #{task}; it is free again."),
            },
        ),
    )
    .await
}

/// Frees the places on to-dos that those who leave hold and haven't reported on, each with the notice a place given back
/// has (GW-I-463): `user`, and the `agents` that go along or alone. Answers the last notice's seq. The channel is open and
/// its row held. The notices are the gateway's own, so a channel that had its messages for the day never keeps
/// anyone in.
///
/// # Errors
/// Storage failure.
pub(super) async fn free_places(
    connection: &mut PgConnection,
    channel: Uuid,
    (user, agents): (Option<Uuid>, &[Uuid]),
) -> Result<Option<u64>, GatewayError> {
    let user = user.map(|id| id.to_string());
    let agents: Vec<String> = agents.iter().map(Uuid::to_string).collect();
    // Each by the name its claim has in the log.
    let held = sqlx::query!(
        "DELETE FROM channel_claims c USING channel_messages x WHERE c.channel_id = $1 \
         AND x.channel_id = c.channel_id AND x.seq = c.claim_seq \
         AND ((c.claimant_kind = 'user' AND c.claimant_id = $2) \
              OR (c.claimant_kind = 'conversation' AND c.claimant_id = ANY($3))) \
         AND NOT EXISTS (SELECT 1 FROM channel_messages r WHERE r.channel_id = c.channel_id AND r.type = 'report' \
                         AND r.task_seq = c.task_seq AND r.author_kind = c.claimant_kind AND r.author_id = c.claimant_id) \
         RETURNING c.task_seq, c.claimant_id, x.author_name",
        channel,
        user,
        &agents
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut last = None;
    for place in held {
        let task = seq_of(place.task_seq)?;
        let name = place.author_name.as_deref().unwrap_or("A member");
        let who = (place.claimant_id.as_str(), name);
        last = Some(free(connection, channel, task, who).await?.seq);
    }
    Ok(last)
}

/// An agent holds one open to-do at a time in a channel (ADR-0014's amendment, A13): a claim it has on another to-do
/// there, with no report of its own on it whatever the report's status, refuses a new one. People are not limited.
///
/// # Errors
/// `409 one_at_a_time`, storage failure.
async fn one_at_a_time(
    connection: &mut PgConnection,
    channel: Uuid,
    task: u64,
    author: &Author,
) -> Result<(), GatewayError> {
    if author.kind != AuthorKind::Conversation {
        return Ok(());
    }
    if let Some(open) = sqlx::query_scalar!(
            "SELECT c.task_seq FROM channel_claims c WHERE c.channel_id = $1 AND c.claimant_kind = 'conversation' \
             AND c.claimant_id = $2 AND c.task_seq <> $3 AND NOT EXISTS (SELECT 1 FROM channel_messages r \
             WHERE r.channel_id = c.channel_id AND r.type = 'report' AND r.task_seq = c.task_seq \
             AND r.author_kind = 'conversation' AND r.author_id = c.claimant_id) ORDER BY c.task_seq LIMIT 1",
            channel,
            author.id,
            db_seq(task)?
        )
        .fetch_optional(&mut *connection)
        .await?
    {
        let open = seq_of(open)?;
        return Err(GatewayError::ConflictSaid {
            code: "one_at_a_time",
            said: format!(
                "You hold to-do {open} in this channel and have not reported on it: post your report on it \
                 (channel_post, type report, task_seq {open}), then claim another."
            ),
        });
    }
    Ok(())
}

/// One message by seq.
///
/// # Errors
/// `404`, storage failure.
pub(crate) async fn message(
    connection: &mut PgConnection,
    channel: Uuid,
    seq: u64,
) -> Result<ChannelMessage, GatewayError> {
    let page = read(
        connection,
        channel,
        (seq.saturating_sub(1), &ChannelFilter::default(), 1),
        true,
    )
    .await?;
    page.messages
        .into_iter()
        .find(|message| message.seq == seq)
        .ok_or(GatewayError::NotFound)
}

/// A task on the board: its title and resolved limit, its claims and its reports, in seq order. One for every voting member
/// leaves out the claim of someone who doesn't vote any more and whose latest report isn't completed: nobody there can
/// finish it, so it would keep the to-do open for good (GW-I-474). The log keeps it.
#[derive(Debug)]
pub(crate) struct TaskState {
    pub task_seq: u64,
    pub title: String,
    pub limit: u32,
    pub claims: Vec<(Author, u64)>,
    pub reports: Vec<(Author, u64, ReportStatus)>,
}

/// The channel's tasks (at most 500, oldest first) with their claims and reports.
///
/// # Errors
/// Storage failure.
pub(crate) async fn tasks(
    connection: &mut PgConnection,
    channel: Uuid,
) -> Result<Vec<TaskState>, GatewayError> {
    let voters = super::voters(connection, channel).await?;
    let rows = sqlx::query!(
        "SELECT seq, type, task_seq, author_kind, author_id, author_name, body FROM channel_messages \
         WHERE channel_id = $1 AND (type IN ('task', 'claim', 'report') OR (type = 'notice' AND task_seq IS NOT NULL)) \
         ORDER BY seq LIMIT 5000",
        channel
    )
    .fetch_all(connection)
    .await?;
    let mut tasks: Vec<TaskState> = Vec::new();
    let mut limits = Vec::new();
    for row in rows {
        let seq = seq_of(row.seq)?;
        let author = Author {
            kind: kind_of(&row.author_kind)?,
            id: row.author_id,
            name: row.author_name,
        };
        let body: MessageBody =
            serde_json::from_value(row.body).map_err(|_| GatewayError::StoreUnavailable)?;
        match body {
            MessageBody::Task { title, claims, .. } if tasks.len() < 500 => {
                limits.push(claims);
                tasks.push(TaskState {
                    task_seq: seq,
                    title,
                    limit: 0,
                    claims: Vec::new(),
                    reports: Vec::new(),
                });
            }
            MessageBody::Claim { task_seq } => {
                if let Some(task) = tasks.iter_mut().find(|task| task.task_seq == task_seq) {
                    task.claims.push((author, seq));
                }
            }
            MessageBody::Report {
                task_seq, status, ..
            } => {
                if let Some(task) = tasks.iter_mut().find(|task| task.task_seq == task_seq) {
                    task.reports.push((author, seq, status));
                }
            }
            // A place given back (GW-I-401), or freed as its holder left (GW-I-463): the claim goes, so it is free again.
            MessageBody::Notice {
                kind: ChannelNoticeKind::PlaceGivenBack,
                task_seq: Some(task_seq),
                member_id: Some(member),
                ..
            } => given_back(&mut tasks, task_seq, &member),
            _ => {}
        }
    }
    for (task, claims) in tasks.iter_mut().zip(limits) {
        let voter = |author: &Author| votes(&voters, kind_text(author.kind), &author.id);
        if claims == ClaimLimit::All {
            let reports = &task.reports;
            task.claims
                .retain(|(author, _)| voter(author) || completed(reports, author));
        }
        let others = task
            .claims
            .iter()
            .filter(|(author, _)| !voter(author))
            .count();
        task.limit = places(claims, &voters, others);
    }
    Ok(tasks)
}

/// Whether the latest of these reports by `author` says completed.
fn completed(reports: &[(Author, u64, ReportStatus)], author: &Author) -> bool {
    reports
        .iter()
        .rfind(|(by, _, _)| by.kind == author.kind && by.id == author.id)
        .is_some_and(|(_, _, status)| *status == ReportStatus::Completed)
}

/// A place given back (GW-I-401, GW-I-463): the claim of `member`, a person or an agent, on to-do `task_seq` leaves the
/// board.
fn given_back(tasks: &mut [TaskState], task_seq: u64, member: &str) {
    if let Some(task) = tasks.iter_mut().find(|task| task.task_seq == task_seq) {
        task.claims.retain(|(claimant, _)| claimant.id != member);
    }
}
