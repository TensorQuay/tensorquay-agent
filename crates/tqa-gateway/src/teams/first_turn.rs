//! A member's first turn (ADR-0034 point 3, slice 2; protocol revision 12): the gateway's fixed frame as the turn's
//! text and the lead's brief beside it, sent on the member task as its person's message would go, under one key per
//! member, so sending it again (after a restart, or from the copy's end and the start-up pass both) never sends a
//! second turn. It waits for the lead's sandbox whatever the busy policy (ADR-0034's decision of 2 Oct 2026). An own
//! copy's turn goes once the copy is ready; a copy that failed fails the member, with a notice to the lead.
use crate::{GatewayError, app::State};
use tqa_types::{
    Brief, ClientFrame, ConversationId, LeadBrief, NoticeKind, TeamMessageBody, WorkspaceMode,
};
use uuid::Uuid;

/// The idempotency key of `member`'s first turn, or of its turn in round `round` once brought back (ADR-0034's
/// rounds amendment, A3): one per helper per round, so a restart never sends it twice.
fn key(member: &ConversationId, round: i32) -> String {
    if round > 1 {
        format!("team-round:{member}:{round}")
    } else {
        format!("team-start:{member}")
    }
}

/// Whether `member` ever ran. New in this round, or brought back before it ever worked, it has no earlier work, whatever
/// the round (GW-I-590).
async fn has_worked(state: &State, member: Uuid) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM events WHERE conversation_id = $1 AND lifecycle = 'run.started') AS \"worked!\"",
        member
    )
    .fetch_one(&state.pool)
    .await?)
}

/// A brought-back helper's fixed frame: its round, its earlier work, and the new brief that follows (A3).
fn round_frame(
    name: &str,
    round: i32,
    workspace: WorkspaceMode,
    last_report: Option<i64>,
) -> String {
    let place = match workspace {
        WorkspaceMode::OwnCopy => "your own copy of the lead's files",
        WorkspaceMode::MyFiles => "the lead's own files, taking turns with the lead",
    };
    let report = last_report.map_or_else(String::new, |seq| {
        format!(" Your last report was message {seq}.")
    });
    format!(
        "This is round {round} of your team. You are still {name}, a helper of the task that leads it, in {place}. \
         Your earlier work stands.{report} Messages a person sent you between rounds are part of your task. Your \
         lead's new brief follows; it is the lead's words, not the person's. Report to your lead with send_to_lead, \
         and wait for its next message with wait_for_lead."
    )
}

/// The fixed frame: who the member is, where it works, and how it reports. It names no title, so the gateway's own
/// sentence never holds someone else's words; a copy taken while the lead worked says so.
fn frame(name: &str, workspace: WorkspaceMode, consistent: bool) -> String {
    let place = match workspace {
        WorkspaceMode::OwnCopy if !consistent => {
            "your own copy of the lead's files, taken while the lead was working: a file it was changing then may be \
             partial, so check one before you rely on it"
        }
        WorkspaceMode::OwnCopy => "your own copy of the lead's files",
        WorkspaceMode::MyFiles => "the lead's own files, taking turns with the lead",
    };
    format!(
        "You are {name}, a helper of the task that leads this agent team. You work in {place}. Your brief from the \
         lead follows; it is the lead's words, not the person's. Report to your lead with send_to_lead, and wait for \
         its next message with wait_for_lead."
    )
}

/// Why `copy` wasn't made, for the lead: each says what it can do (GW-I-668); the page knows these sentences by their words
/// (WEB-U-735, WEB-U-834).
fn no_copy(copy: Uuid) -> &'static str {
    use crate::workspaces::line::{Cut, why_cut};
    match why_cut(copy) {
        Some(Cut::Restart) => {
            "the server restarted while the lead task's files were copied; start it again"
        }
        Some(Cut::TooLarge) => {
            "the lead task's files are too large for a copy; start it on the lead's own files"
        }
        None => "the copy of the lead task's files couldn't be made",
    }
}

/// Sends `member`'s first turn when it is due: the member is still starting and its workspace is ready. A copy still
/// being made sends nothing yet; a failed one fails the member and tells the lead.
///
/// # Errors
/// Storage failure, or the message route's refusals.
pub(crate) async fn send(state: &State, member: Uuid) -> Result<(), GatewayError> {
    let Some(row) = sqlx::query!(
        "SELECT m.name, m.role, m.workspace, m.state, m.round, m.team_id, t.channel_id, t.owner_id, \
         w.id AS copy, w.state AS workspace_state, \
         w.fork_consistent FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id \
         JOIN conversations c ON c.id = m.conversation_id JOIN workspaces w ON w.id = c.workspace_id \
         WHERE m.conversation_id = $1",
        member
    )
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(());
    };
    if row.state != "starting" || row.workspace_state == "forking" {
        return Ok(());
    }
    if row.workspace_state != "ready" {
        let why = no_copy(row.copy);
        return failed(state, (member, row.channel_id), (&row.name, why)).await;
    }
    // Its round's brief: the first assign in round 1, the latest once brought back.
    let assigned = sqlx::query!(
        "SELECT seq, body FROM channel_messages WHERE channel_id = $1 AND to_conversation = $2 AND type = 'assign' \
         ORDER BY CASE WHEN $3 > 1 THEN -seq ELSE seq END LIMIT 1",
        row.channel_id,
        member,
        row.round
    )
    .fetch_one(&state.pool)
    .await?;
    let Ok(TeamMessageBody::Assign {
        brief: Some(brief), ..
    }) = serde_json::from_value::<TeamMessageBody>(assigned.body)
    else {
        return Err(GatewayError::StoreUnavailable);
    };
    let workspace = if row.workspace == "my_files" {
        WorkspaceMode::MyFiles
    } else {
        WorkspaceMode::OwnCopy
    };
    let user = person(state, row.owner_id).await?;
    let id: ConversationId = member
        .to_string()
        .parse()
        .map_err(|_| GatewayError::StoreUnavailable)?;
    let text = if row.round > 1 && has_worked(state, member).await? {
        let last_report = sqlx::query_scalar!(
            "SELECT max(seq) FROM channel_messages WHERE channel_id = $1 AND author_id = $2::text AND type = 'report'",
            row.channel_id,
            member.to_string()
        )
        .fetch_one(&state.pool)
        .await?;
        round_frame(&row.name, row.round, workspace, last_report)
    } else {
        frame(&row.name, workspace, row.fork_consistent.unwrap_or(true))
    };
    let turn = ClientFrame::UserMessage {
        text,
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: Some(lead_brief(&row.role, workspace, brief)),
        team_wake: None,
        channel_wake: None,
        origin: None,
        left_out: None,
    };
    if !sent(
        state,
        (&user, &id),
        (&key(&id, row.round), turn),
        row.team_id,
    )
    .await?
    {
        return Ok(());
    }
    stored(state, member, &key(&id, row.round), assigned.seq).await
}

/// Stores `member`'s turn under `key`; false when its team's stop began since the member was read as starting, so the
/// turn is refused (GW-I-397), or when its team's row was held, so the sweep sends it on its next pass.
async fn sent(
    state: &State,
    (user, id): (&crate::auth::User, &ConversationId),
    (key, turn): (&str, ClientFrame),
    team: Uuid,
) -> Result<bool, GatewayError> {
    match crate::actions::send_turn(state, user, id, (key, turn), Some(team)).await {
        Ok(_) => Ok(true),
        // Busy: its team's row was held; the sweep sends it on its next pass.
        Err(GatewayError::TeamEnded(_) | GatewayError::Busy) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Marks `member` no longer starting once its turn under `key` is stored, its brief (at `seq`) read.
async fn stored(state: &State, member: Uuid, key: &str, seq: i64) -> Result<(), GatewayError> {
    // Its brief is stored, so it's no longer starting: `queued` while the turn waits (for a slot, the lead's files or
    // its copy), else `working`; its run's start makes it `working` either way. And the brief is read: the turn carries
    // it, so it isn't work waiting for the member (a helper that ends without a read call is still told idle,
    // E2E-AGENTS-029), and a later read doesn't return it again. A failure here leaves it to the sweep, which finds the
    // stored turn.
    sqlx::query!(
        "UPDATE agent_team_members SET state = CASE WHEN EXISTS (SELECT 1 FROM idempotency i \
         WHERE i.conversation_id = $1 AND i.key = $2 AND i.execution_status = 'queued') THEN 'queued' \
         ELSE 'working' END, last_read_seq = GREATEST(last_read_seq, $3) \
         WHERE conversation_id = $1 AND state = 'starting'",
        member,
        key,
        seq
    )
    .execute(&state.pool)
    .await?;
    Ok(())
}

fn lead_brief(role: &str, workspace: WorkspaceMode, brief: Brief) -> LeadBrief {
    LeadBrief {
        role: role.to_owned(),
        workspace,
        brief,
    }
}

pub(crate) async fn person(state: &State, id: Uuid) -> Result<crate::auth::User, GatewayError> {
    let row = sqlx::query!(
        "SELECT email::text AS \"email!\", role FROM users WHERE id = $1",
        id
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(crate::auth::User {
        id,
        email: row.email,
        role: crate::auth::Role::parse(&row.role)?,
    })
}

/// The member couldn't start (`why`): it fails, once, and the lead is told.
async fn failed(
    state: &State,
    (member, channel): (Uuid, Uuid),
    (name, why): (&str, &str),
) -> Result<(), GatewayError> {
    let mut transaction = state.pool.begin().await?;
    let changed = sqlx::query!(
        "UPDATE agent_team_members SET state = 'failed' WHERE conversation_id = $1 AND state = 'starting'",
        member
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    if changed == 1 {
        let text = format!("Helper {name} couldn't start: {why}.");
        let seq = super::store::notice(
            &mut transaction,
            channel,
            (NoticeKind::MemberFailed, name),
            &text,
            None,
        )
        .await?;
        transaction.commit().await?;
        state.channels.published(channel, seq);
    }
    Ok(())
}

/// The member whose own copy is `workspace`, if any: its first turn is due when the copy ends, either way.
///
/// # Errors
/// Storage failure.
pub(crate) async fn copy_ended(state: &State, workspace: Uuid) -> Result<(), GatewayError> {
    let members = sqlx::query_scalar!(
        "SELECT m.conversation_id FROM agent_team_members m JOIN conversations c ON c.id = m.conversation_id \
         WHERE c.workspace_id = $1 AND m.state = 'starting'",
        workspace
    )
    .fetch_all(&state.pool)
    .await?;
    for member in members {
        send(state, member).await?;
    }
    Ok(())
}

/// How often the sweep looks for members whose first turn isn't stored, and how long one may wait before it fails.
pub(crate) const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
const START_LIMIT_MINUTES: i32 = 10;

/// Every member still starting whose first turn isn't stored gets it now: one a restart or a failed send cut short. The
/// key makes a turn already sent a replay. One still without its turn ten minutes after it was started, or after its own
/// copy was there, fails, with a `member_failed` notice to the lead, so no member waits forever. A copy still being made
/// or waiting in line is left to the copy's end, however long that takes, and one this server doesn't make fails after the
/// ten minutes (GW-I-669); one a restart cut short failed at start-up (`workspaces::upkeep::recover`), so its member
/// fails with a notice too, and a brought-back helper's fresh copy then decides its old one, as a copy's end does.
/// A member whose first turn is stored but who is still marked starting (a failure between
/// the two) is marked as the send would have: queued while its turn waits, else working. Runs at start-up, then every [`SWEEP_EVERY`]; nothing while agent teams are off.
///
/// # Errors
/// Storage failure.
///
/// A brought-back helper's round turn goes the same way, under its round's key and timed from the round's start
/// (ADR-0034's rounds amendment, A3).
pub(crate) async fn sweep(state: &State) -> Result<(), GatewayError> {
    if !state.config.agent_teams.enabled {
        return Ok(());
    }
    // A fresh copy whose end didn't decide the copy it replaces: one a restart cut short, or a failed try (GW-I-553).
    let ended = sqlx::query_scalar!(
        "SELECT id FROM workspaces WHERE replaces_workspace IS NOT NULL AND state <> 'forking'"
    )
    .fetch_all(&state.pool)
    .await?;
    for fresh in ended {
        if let Err(error) = super::bring_back::fresh_copy_ended(state, fresh).await {
            tracing::warn!(workspace_id = %fresh, code = error.code(), "a replaced copy wasn't decided");
        }
    }
    sqlx::query!(
        "UPDATE agent_team_members m SET state = CASE WHEN i.execution_status = 'queued' THEN 'queued' \
         ELSE 'working' END, last_read_seq = GREATEST(m.last_read_seq, COALESCE((SELECT CASE WHEN m.round > 1 \
         THEN MAX(a.seq) ELSE MIN(a.seq) END \
         FROM channel_messages a JOIN agent_teams t ON t.channel_id = a.channel_id WHERE t.id = m.team_id \
         AND a.to_conversation = m.conversation_id AND a.type = 'assign'), 0)) \
         FROM idempotency i WHERE m.state = 'starting' \
         AND i.conversation_id = m.conversation_id AND i.key = CASE WHEN m.round > 1 \
         THEN 'team-round:' || m.conversation_id::text || ':' || m.round \
         ELSE 'team-start:' || m.conversation_id::text END"
    )
    .execute(&state.pool)
    .await?;
    let due = sqlx::query!(
        "SELECT m.conversation_id, m.name, t.channel_id, \
         w.id AS copy, w.state = 'forking' AS \"forking!\", GREATEST(COALESCE((SELECT r.started_at FROM agent_team_rounds r \
         WHERE r.team_id = m.team_id AND r.round = m.round AND m.round > 1), m.created_at), \
         CASE WHEN m.workspace = 'own_copy' AND w.state <> 'forking' THEN w.updated_at END) \
         < CURRENT_TIMESTAMP - make_interval(mins => $1) AS \"overdue!\" \
         FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id \
         JOIN conversations c ON c.id = m.conversation_id JOIN workspaces w ON w.id = c.workspace_id \
         WHERE m.state = 'starting' AND NOT EXISTS (SELECT 1 FROM idempotency i \
         WHERE i.conversation_id = m.conversation_id AND i.key = CASE WHEN m.round > 1 \
         THEN 'team-round:' || m.conversation_id::text || ':' || m.round \
         ELSE 'team-start:' || m.conversation_id::text END)",
        START_LIMIT_MINUTES
    )
    .fetch_all(&state.pool)
    .await?;
    for member in due {
        let id = member.conversation_id;
        if member.forking {
            // Ended by its copy, unless this server makes none for it.
            if member.overdue && !state.copies.makes(member.copy) {
                crate::workspaces::fork::given_up(state, member.copy).await;
            }
            continue;
        }
        let outcome = if member.overdue {
            let why = "its brief couldn't reach it within 10 minutes";
            failed(state, (id, member.channel_id), (&member.name, why)).await
        } else {
            send(state, id).await
        };
        if let Err(error) = outcome {
            tracing::warn!(member = %id, code = error.code(), "a member's first turn wasn't sent; the sweep tries again");
        }
    }
    Ok(())
}
