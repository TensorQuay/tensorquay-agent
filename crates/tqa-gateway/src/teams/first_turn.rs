//! A member's first turn (ADR-0034 point 3, slice 2; protocol revision 12): the gateway's fixed frame as the turn's
//! text and the lead's brief beside it, sent on the member task as its person's message would go, under one key per
//! member, so sending it again (after a restart, or from the copy's end and the start-up pass both) never sends a
//! second turn. It waits for the lead's sandbox whatever the busy policy (ADR-0034's decision of 2 Oct 2026). An own
//! copy's turn goes once the copy is ready; a copy that failed fails the member, with a notice to the lead. So does an
//! environment that didn't start, which drops the turn with it ([`dropped`]); whatever starts that member again sends its
//! brief first ([`again`], GW-I-840 to GW-I-845).
use crate::{GatewayError, app::State};
use tqa_types::{
    Brief, ClientFrame, ConversationId, LeadBrief, NoticeKind, TeamMessageBody, WorkspaceMode,
};
use uuid::Uuid;

/// The idempotency key of `member`'s first turn, or of its turn in round `round` once brought back (ADR-0034's
/// rounds amendment, A3): one per helper per round, so a restart never sends it twice.
fn key(member: &Uuid, round: i32) -> String {
    if round > 1 {
        format!("team-round:{member}:{round}")
    } else {
        format!("team-start:{member}")
    }
}

/// The last turn stored to start a member in its round: its first one, or one sent again after an environment that didn't
/// start dropped that.
struct Try {
    key: String,
    failed: bool,
    /// The number of the next one: after the highest so far, as the store may have lost earlier ones (GW-I-864).
    next: i64,
    created_at: time::OffsetDateTime,
}

/// `member`'s last [`Try`] under `first`, its key in this round.
async fn last_try(state: &State, member: Uuid, first: &str) -> Result<Option<Try>, GatewayError> {
    Ok(sqlx::query_as!(
        Try,
        "SELECT key, execution_status = 'failed' AS \"failed!\", \
         COALESCE(MAX(substring(key FROM ':again-([0-9]{1,9})$')::bigint) OVER (), 0) + 1 AS \"next!\", created_at \
         FROM idempotency WHERE conversation_id = $1 AND (key = $2 OR starts_with(key, $2 || ':again-')) \
         ORDER BY ordinal DESC LIMIT 1",
        member,
        first
    )
    .fetch_optional(&state.pool)
    .await?)
}

/// The key of the try with this number: one per dropped turn, so two callers at once send one turn.
fn again_key(first: &str, number: i64) -> String {
    format!("{first}:again-{number}")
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
        None => {
            "the copy of the lead task's files couldn't be made; start it again, or on the lead's own files"
        }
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
    let first = key(&member, row.round);
    let last = last_try(state, member, &first).await?;
    let member = Starting {
        id: member,
        channel: row.channel_id,
        team: row.team_id,
        owner: row.owner_id,
        name: row.name,
        role: row.role,
        my_files: row.workspace == "my_files",
        round: row.round,
        consistent: row.fork_consistent.unwrap_or(true),
    };
    // Its round's brief: the first assign in round 1, the latest once brought back or sent again.
    let latest = row.round > 1
        || last
            .as_ref()
            .is_some_and(|last| last.failed || last.key != first);
    let brief = brief(state, &member, latest).await?;
    let key = match last {
        None => first,
        // Its turn is stored: this replays it.
        Some(last) if !last.failed => last.key,
        // Started again since, with a new brief.
        Some(last) if brief.created_at > last.created_at => again_key(&first, last.next),
        Some(_) => return dropped(&state.pool, member.id, By::Later).await,
    };
    deliver(state, &member, (&key, brief)).await?;
    Ok(())
}

/// A member whose first turn is due.
struct Starting {
    id: Uuid,
    channel: Uuid,
    team: Uuid,
    owner: Uuid,
    name: String,
    role: String,
    my_files: bool,
    round: i32,
    /// Its copy was taken while the lead's files stood still.
    consistent: bool,
}

/// A member's brief as its lead gave it, at `seq` of the team's log.
struct Given {
    seq: i64,
    brief: Brief,
    created_at: time::OffsetDateTime,
}

/// The first brief `member` was given, or the `latest`.
async fn brief(state: &State, member: &Starting, latest: bool) -> Result<Given, GatewayError> {
    let assigned = sqlx::query!(
        "SELECT seq, body, created_at FROM channel_messages WHERE channel_id = $1 AND to_conversation = $2 \
         AND type = 'assign' AND jsonb_typeof(body->'brief') = 'object' \
         ORDER BY CASE WHEN $3 THEN -seq ELSE seq END LIMIT 1",
        member.channel,
        member.id,
        latest
    )
    .fetch_one(&state.pool)
    .await?;
    let Ok(TeamMessageBody::Assign {
        brief: Some(brief), ..
    }) = serde_json::from_value::<TeamMessageBody>(assigned.body)
    else {
        return Err(GatewayError::StoreUnavailable);
    };
    Ok(Given {
        seq: assigned.seq,
        brief,
        created_at: assigned.created_at,
    })
}

/// Sends `member` its turn with its brief under `key`, and marks it no longer starting; false when the turn was refused
/// for now ([`sent`]).
async fn deliver(
    state: &State,
    member: &Starting,
    (key, given): (&str, Given),
) -> Result<bool, GatewayError> {
    let workspace = if member.my_files {
        WorkspaceMode::MyFiles
    } else {
        WorkspaceMode::OwnCopy
    };
    let user = person(state, member.owner).await?;
    let id: ConversationId = member
        .id
        .to_string()
        .parse()
        .map_err(|_| GatewayError::StoreUnavailable)?;
    let mut text = if member.round > 1 && has_worked(state, member.id).await? {
        let last_report = sqlx::query_scalar!(
            "SELECT max(seq) FROM channel_messages WHERE channel_id = $1 AND author_id = $2::text AND type = 'report'",
            member.channel,
            member.id.to_string()
        )
        .fetch_one(&state.pool)
        .await?;
        round_frame(&member.name, member.round, workspace, last_report)
    } else {
        frame(&member.name, workspace, member.consistent)
    };
    if !member.my_files
        && let Some(missing) = missing(state, member.id).await?
    {
        text.push(' ');
        text.push_str(&missing);
    }
    let turn = ClientFrame::UserMessage {
        text,
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: Some(lead_brief(&member.role, workspace, given.brief)),
        team_wake: None,
        channel_wake: None,
        origin: None,
        left_out: None,
    };
    if !sent(state, (&user, &id), (key, turn), member.team).await? {
        return Ok(false);
    }
    stored(state, member.id, key, given.seq).await?;
    Ok(true)
}

/// What `member`'s own copy is without, in words (GW-I-876).
async fn missing(state: &State, member: Uuid) -> Result<Option<String>, GatewayError> {
    let row = sqlx::query!(
        "SELECT workspace_id, backend FROM conversations WHERE id=$1",
        member
    )
    .fetch_optional(&state.pool)
    .await?;
    Ok(row.and_then(|row| crate::workspaces::left_out::sentence(row.workspace_id)))
}

/// Whom a member's brief is sent again for.
#[derive(Clone, Copy)]
pub(crate) enum For {
    /// A team message it hasn't read, after this place in the log: one try for what came since the last one, so a start
    /// that always fails is never tried in a loop.
    Message(i64),
    /// A person, who writes to it now.
    Person,
}

/// What [`again`] found.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Owed {
    /// No brief is owed: any other task, and a member that has read its own.
    No,
    /// The brief goes first: it was sent, or nothing new asks for it yet.
    Yes,
    /// The same, and it wasn't sent: its team's row was held.
    Busy,
}

/// Sends `member` its brief again, when its environment didn't start and dropped the turn that held it: first, before
/// whatever else starts it, so the caller sends no turn of its own while the brief is owed (GW-I-841, GW-I-842).
///
/// # Errors
/// Storage failure, or the message route's refusals.
pub(crate) async fn again(state: &State, member: Uuid, why: For) -> Result<Owed, GatewayError> {
    let Some(row) = sqlx::query!(
        "SELECT m.name, m.role, m.workspace, m.round, m.team_id, t.channel_id, t.owner_id, w.fork_consistent \
         FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id \
         JOIN conversations c ON c.id = m.conversation_id JOIN workspaces w ON w.id = c.workspace_id \
         WHERE m.conversation_id = $1 AND t.state = 'running' AND m.state NOT IN ('starting', 'stopped') \
         AND NOT (m.state = 'failed' AND NOT m.failed_run)",
        member
    )
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Owed::No);
    };
    let first = key(&member, row.round);
    let Some(last) = last_try(state, member, &first).await? else {
        return Ok(Owed::No);
    };
    // Also after a run that went without it, as a person's message does in a full workspace (GW-I-851).
    if !last.failed {
        return Ok(Owed::No);
    }
    if let For::Message(after) = why
        && !written_since(state, (row.channel_id, member), (after, last.created_at)).await?
    {
        return Ok(Owed::Yes);
    }
    let member = Starting {
        id: member,
        channel: row.channel_id,
        team: row.team_id,
        owner: row.owner_id,
        name: row.name,
        role: row.role,
        my_files: row.workspace == "my_files",
        round: row.round,
        consistent: row.fork_consistent.unwrap_or(true),
    };
    let given = brief(state, &member, true).await?;
    let key = again_key(&first, last.next);
    if deliver(state, &member, (&key, given)).await? {
        Ok(Owed::Yes)
    } else {
        Ok(Owed::Busy)
    }
}

/// Whether `member` was written to after place `after` of the log and after the time `since`.
async fn written_since(
    state: &State,
    (channel, member): (Uuid, Uuid),
    (after, since): (i64, time::OffsetDateTime),
) -> Result<bool, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM channel_messages WHERE channel_id = $1 AND seq > $3 AND created_at > $4 \
         AND (to_conversation = $2 OR to_kind IN ('members', 'team'))) AS \"written!\"",
        channel,
        member,
        after,
        since
    )
    .fetch_one(&state.pool)
    .await?)
}

/// [`again`] for a person's message to `member`, asked before it is stored, so the brief is the turn before it. The team's
/// row may be held for a moment by a post or a read: asked again a few times, then refused as busy, never sent without. Only
/// a full workspace keeps the brief back and lets the person's message go: it may be the one that asks to make room
/// (GW-I-473), and the brief follows with the next message.
///
/// # Errors
/// As [`again`] and [`begun`]; `429 busy`.
pub(crate) async fn before_message(state: &State, id: &ConversationId) -> Result<(), GatewayError> {
    let member = crate::conversations::uuid(id)?;
    for _ in 0..ASKS {
        let brief = match begun(state, member).await {
            Ok(true) => again(state, member, For::Person).await,
            Ok(false) => Ok(Owed::Busy),
            Err(error) => Err(error),
        };
        match brief {
            Ok(Owed::Busy) => {}
            Ok(Owed::No | Owed::Yes)
            | Err(GatewayError::Conflict(crate::actions::no_room::REASON)) => return Ok(()),
            Err(error) => return Err(error),
        }
        tokio::time::sleep(ASK_EVERY).await;
    }
    Err(GatewayError::Busy)
}

/// Whether `member`'s first turn is stored, or it needs none, so that a person's message may be stored after it. One that is due is
/// sent now: until the sweep's next pass the message would be the first thing the helper reads, and its brief the second
/// (GW-I-873). False when its team's row was held.
///
/// # Errors
/// As [`send`]; `409 workspace_not_ready` while its copy is made, `409 workspace_copy_failed` once that failed, and
/// `409 helper_not_started` for one that failed for want of its brief: it has no seat any more, and would work without one.
async fn begun(state: &State, member: Uuid) -> Result<bool, GatewayError> {
    for sent in [false, true] {
        let Some(row) = sqlx::query!(
            "SELECT m.state, m.failed_run, w.state AS files, \
             EXISTS (SELECT 1 FROM events e WHERE e.conversation_id = m.conversation_id) AS \"history!\" FROM agent_team_members m \
             JOIN agent_teams t ON t.id = m.team_id JOIN conversations c ON c.id = m.conversation_id \
             JOIN workspaces w ON w.id = c.workspace_id WHERE m.conversation_id = $1 AND t.state = 'running'",
            member
        )
        .fetch_optional(&state.pool)
        .await?
        else {
            return Ok(true);
        };
        match row.state.as_str() {
            "starting" if row.files != "ready" => {
                return Err(crate::workspaces::not_ready(&row.files));
            }
            "starting" if !sent => send(state, member).await?,
            "starting" => return Ok(false),
            // Brought back for a round that it couldn't join, it still has its earlier work to be asked about.
            "failed" if row.failed_run || row.history => return Ok(true),
            "failed" if row.files != "ready" => {
                return Err(crate::workspaces::not_ready(&row.files));
            }
            "failed" => return Err(GatewayError::Conflict(NOT_STARTED)),
            _ => return Ok(true),
        }
    }
    Ok(false)
}

/// The refusal of a person's message to a helper that couldn't start and never read its brief.
const NOT_STARTED: &str = "helper_not_started";

/// How often, and how far apart, a person's message asks for the brief before it.
const ASKS: u32 = 10;
const ASK_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

/// Why a member's environment didn't start, for its lead; the page knows these sentences by their words (WEB-U-930).
fn no_start(code: Option<&str>, cause: Option<&str>) -> &'static str {
    match (code, cause) {
        (_, Some("memory")) => "its environment ran out of memory while it started",
        (Some("decision_engine_unavailable"), _) => "its decision engine isn't available",
        (Some(crate::actions::held::RUNTIME_TOO_OLD), _) => "its environment is too old for it",
        _ => "its environment didn't start",
    }
}

/// Who found a member's turn dropped.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum By {
    /// The start that failed, as it drops the turn.
    Start,
    /// Someone who reads the member later: the sweep, or a send.
    Later,
}

/// Fails `member`, whose turn with its brief was dropped since its environment didn't start, and tells its lead with the
/// reason: it read as working, and nobody would start it or knew (GW-I-840). It keeps its seat, and a message to it, or
/// starting it again, sends the brief first. Nothing for a team that no longer runs, or a turn that wasn't dropped. Each
/// failed start is told once, whoever comes first (GW-I-850): later readers leave a member alone that has failed already, and
/// a start that meets such a one, as its brief was being sent again, looks whether it was told of.
///
/// # Errors
/// Storage failure.
pub(crate) async fn dropped(pool: &sqlx::PgPool, member: Uuid, by: By) -> Result<(), GatewayError> {
    for _ in 0..BEGINS {
        if told(pool, member, by).await? {
            return Ok(());
        }
        tokio::time::sleep(BEGIN_AGAIN).await;
    }
    Err(GatewayError::StoreUnavailable)
}

/// How often [`dropped`] begins anew, and how long it waits before.
const BEGINS: u32 = 20;
const BEGIN_AGAIN: std::time::Duration = std::time::Duration::from_millis(50);

/// One try of [`dropped`]; false when this transaction began before the start it found had failed. Its notice would carry that
/// earlier time, and the next to look would take it for an older start's.
async fn told(pool: &sqlx::PgPool, member: Uuid, by: By) -> Result<bool, GatewayError> {
    let mut transaction = pool.begin().await?;
    // In a statement of its own, so that the next sees what whoever held it stored.
    sqlx::query!(
        "SELECT conversation_id FROM agent_team_members WHERE conversation_id = $1 FOR UPDATE",
        member
    )
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(row) = sqlx::query!(
        "SELECT m.name, t.channel_id, l.execution_error, l.execution_cause, l.failures AS \"failures!\", \
         l.updated_at <= CURRENT_TIMESTAMP AS \"after!\" \
         FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id, \
         LATERAL (SELECT i.execution_status, i.execution_error, i.execution_cause, i.updated_at, \
           count(*) FILTER (WHERE i.execution_status = 'failed') OVER () AS failures \
           FROM idempotency i, (SELECT CASE WHEN m.round > 1 \
           THEN 'team-round:' || m.conversation_id::text || ':' || m.round \
           ELSE 'team-start:' || m.conversation_id::text END AS key) f WHERE i.conversation_id = m.conversation_id \
           AND (i.key = f.key OR starts_with(i.key, f.key || ':again-')) ORDER BY i.ordinal DESC LIMIT 1) l \
         WHERE m.conversation_id = $1 AND t.state = 'running' AND l.execution_status = 'failed' \
         AND (m.state IN ('starting', 'queued', 'working') OR ($2 AND m.state <> 'stopped' \
         AND NOT (m.state = 'failed' AND NOT m.failed_run) AND NOT EXISTS (SELECT 1 FROM channel_messages n WHERE n.channel_id = t.channel_id AND n.type = 'notice' \
         AND n.body->>'kind' = 'member_failed' AND n.body->>'member' = m.name AND n.created_at >= l.updated_at)))",
        member,
        by == By::Start
    )
    .fetch_optional(&mut *transaction)
    .await?
    else {
        return Ok(true);
    };
    if !row.after {
        return Ok(false);
    }
    sqlx::query!(
        "UPDATE agent_team_members SET state = 'failed', failed_run = true, failures = failures + 1 \
         WHERE conversation_id = $1",
        member
    )
    .execute(&mut *transaction)
    .await?;
    let (name, why) = (
        &row.name,
        no_start(
            row.execution_error.as_deref(),
            row.execution_cause.as_deref(),
        ),
    );
    let text = if row.failures > 1 {
        format!(
            "Helper {name} couldn't start: {why}, {} times now. It hasn't read its brief. Don't wait for it: do its \
             part another way, or tell your person. A message to it tries once more.",
            row.failures
        )
    } else {
        format!(
            "Helper {name} couldn't start: {why}. It hasn't read its brief yet. A message to it starts it again, with \
             its brief first."
        )
    };
    super::store::notice(
        &mut transaction,
        row.channel_id,
        (NoticeKind::MemberFailed, name),
        &text,
        None,
    )
    .await?;
    transaction.commit().await?;
    Ok(true)
}

/// Whether `key` is that of a turn that holds a member's brief.
pub(crate) fn holds_brief(key: &str) -> bool {
    key.starts_with("team-start:") || key.starts_with("team-round:")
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
    // A turn dropped meanwhile leaves it failed. One whose brief was sent again reads as failed until here.
    sqlx::query!(
        "UPDATE agent_team_members SET state = CASE WHEN EXISTS (SELECT 1 FROM idempotency i \
         WHERE i.conversation_id = $1 AND i.key = $2 AND i.execution_status = 'queued') THEN 'queued' \
         ELSE 'working' END, failed_run = false, last_read_seq = GREATEST(last_read_seq, $3) \
         WHERE conversation_id = $1 AND (state IN ('starting', 'waiting', 'done') \
         OR (state = 'failed' AND failed_run)) \
         AND NOT EXISTS (SELECT 1 FROM idempotency i \
         WHERE i.conversation_id = $1 AND i.key = $2 AND i.execution_status = 'failed')",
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
    settle(state).await?;
    let due = sqlx::query!(
        "SELECT m.conversation_id, m.name, t.channel_id, \
         w.id AS copy, w.state = 'forking' AS \"forking!\", GREATEST(COALESCE((SELECT r.started_at FROM agent_team_rounds r \
         WHERE r.team_id = m.team_id AND r.round = m.round AND m.round > 1), m.created_at), \
         CASE WHEN m.workspace = 'own_copy' AND w.state <> 'forking' THEN w.updated_at END, \
         CASE WHEN l.execution_status = 'failed' THEN (SELECT MAX(a.created_at) FROM channel_messages a \
         WHERE a.channel_id = t.channel_id AND a.to_conversation = m.conversation_id AND a.type = 'assign') END) \
         < CURRENT_TIMESTAMP - make_interval(mins => $1) AS \"overdue!\" \
         FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id \
         JOIN conversations c ON c.id = m.conversation_id JOIN workspaces w ON w.id = c.workspace_id \
         LEFT JOIN LATERAL (SELECT i.execution_status FROM idempotency i, (SELECT CASE WHEN m.round > 1 \
         THEN 'team-round:' || m.conversation_id::text || ':' || m.round \
         ELSE 'team-start:' || m.conversation_id::text END AS key) f WHERE i.conversation_id = m.conversation_id \
         AND (i.key = f.key OR starts_with(i.key, f.key || ':again-')) ORDER BY i.ordinal DESC LIMIT 1) l ON true \
         WHERE m.state = 'starting' AND (l.execution_status IS NULL OR l.execution_status = 'failed')",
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

/// Finishes what a gateway that ended left between a member's turn and its state: a member still starting whose turn is
/// stored is marked as the send would have, and one whose turn was dropped with its environment's start fails
/// ([`dropped`], GW-I-844). One started again since, with a new brief, is due instead, and a run since the drop says that
/// it works.
async fn settle(state: &State) -> Result<(), GatewayError> {
    let left = sqlx::query!(
        "SELECT m.conversation_id, l.key, l.execution_status = 'failed' AS \"failed!\", \
         COALESCE((SELECT CASE WHEN m.round > 1 OR l.key <> l.first THEN MAX(a.seq) ELSE MIN(a.seq) END \
         FROM channel_messages a WHERE a.channel_id = t.channel_id AND a.to_conversation = m.conversation_id \
         AND a.type = 'assign' AND jsonb_typeof(a.body->'brief') = 'object'), 0) AS \"brief!\" \
         FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id, \
         LATERAL (SELECT i.key, f.key AS first, i.execution_status, i.created_at FROM idempotency i, \
         (SELECT CASE WHEN m.round > 1 THEN 'team-round:' || m.conversation_id::text || ':' || m.round \
         ELSE 'team-start:' || m.conversation_id::text END AS key) f WHERE i.conversation_id = m.conversation_id \
         AND (i.key = f.key OR starts_with(i.key, f.key || ':again-')) ORDER BY i.ordinal DESC LIMIT 1) l \
         WHERE (m.state = 'starting' AND l.execution_status <> 'failed') \
         OR (m.state IN ('starting', 'queued', 'working') AND l.execution_status = 'failed' \
         AND NOT EXISTS (SELECT 1 FROM events e WHERE e.conversation_id = m.conversation_id \
         AND e.lifecycle IS NOT NULL AND e.created_at > l.created_at) \
         AND NOT (m.state = 'starting' AND EXISTS (SELECT 1 FROM channel_messages a WHERE a.channel_id = t.channel_id \
         AND a.to_conversation = m.conversation_id AND a.type = 'assign' AND jsonb_typeof(a.body->'brief') = 'object' \
         AND a.created_at > l.created_at)))"
    )
    .fetch_all(&state.pool)
    .await?;
    for member in left {
        if member.failed {
            dropped(&state.pool, member.conversation_id, By::Later).await?;
        } else {
            stored(state, member.conversation_id, &member.key, member.brief).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "first_turn_tests.rs"]
pub(crate) mod tests;
