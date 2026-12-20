//! The one rule for whether a task may go on running (GW-I-461, GW-I-444): its person is enabled, and owns its
//! workspace or has "Can edit" on it. Asked wherever a task could start work, receive a turn or be given a file.
use crate::GatewayError;
use sqlx::PgConnection;
use uuid::Uuid;

/// The refusal's code when the person can no longer edit the workspace, on the API and as a task's `cannot_run`.
pub(crate) const CODE: &str = "workspace_edit_required";

/// Why a task may not run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MayNot {
    /// Its person is switched off.
    PersonOff,
    /// Its person can no longer edit its workspace.
    WorkspaceEdit,
}

impl MayNot {
    /// The refusal that a caller gets.
    pub(crate) const fn refusal(self) -> GatewayError {
        match self {
            Self::PersonOff => GatewayError::Unauthorized,
            Self::WorkspaceEdit => GatewayError::Denied(CODE),
        }
    }
}

/// The rule, from what a query read: whether the task's person is enabled, and whether they own its workspace or have
/// "Can edit" on it.
pub(crate) const fn answer(enabled: bool, edits: bool) -> Option<MayNot> {
    match (enabled, edits) {
        (false, _) => Some(MayNot::PersonOff),
        (true, false) => Some(MayNot::WorkspaceEdit),
        (true, true) => None,
    }
}

/// Those of `tasks` that may not run now, and why. The rule's one query; a worker's pass reads the same two facts in
/// its own (`SandboxManager::observe_activity`). No row is held: what changes right after this
/// is caught by whoever asks next. An unknown task isn't answered.
///
/// # Errors
/// Storage failure.
pub(crate) async fn refused(
    connection: &mut PgConnection,
    tasks: &[Uuid],
) -> Result<Vec<(Uuid, MayNot)>, GatewayError> {
    Ok(ask(connection, tasks)
        .await?
        .into_iter()
        .filter_map(|(task, why)| Some((task, why?)))
        .collect())
}

async fn ask(
    connection: &mut PgConnection,
    tasks: &[Uuid],
) -> Result<Vec<(Uuid, Option<MayNot>)>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT c.id, u.disabled_at IS NULL AS \"enabled!\", (w.owner_id = c.owner_id OR EXISTS ( \
           SELECT 1 FROM workspace_shares s WHERE s.workspace_id = w.id AND s.user_id = c.owner_id AND s.access = 'write' \
         )) AS \"edits!\" \
         FROM conversations c JOIN users u ON u.id = c.owner_id JOIN workspaces w ON w.id = c.workspace_id \
         WHERE c.id = ANY($1)",
        tasks
    )
    .fetch_all(connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.id, answer(row.enabled, row.edits)))
        .collect())
}

/// Why `task` may not run now; `None` when it may. As [`refused`], no row is held.
///
/// # Errors
/// `404` for an unknown task; storage failure.
pub(crate) async fn why_not(
    connection: &mut PgConnection,
    task: Uuid,
) -> Result<Option<MayNot>, GatewayError> {
    let (_, why) = ask(connection, &[task])
        .await?
        .pop()
        .ok_or(GatewayError::NotFound)?;
    Ok(why)
}

/// Refuses unless `task` may run, and keeps the answer true until the caller's transaction ends: the person's row and
/// their share are held, so a change of either waits for the caller, and one under way is waited for here. Ask it
/// before a team's rows are read: switching a person off holds their row and then wants their teams'.
///
/// # Errors
/// [`MayNot::refusal`]; `404` for an unknown task; storage failure.
pub(crate) async fn hold(connection: &mut PgConnection, task: Uuid) -> Result<(), GatewayError> {
    // The weakest lock that switching off waits for (`auth/users.rs` takes the row FOR UPDATE), so that the times
    // noted on the row by each request don't wait for a message.
    sqlx::query!(
        "SELECT u.id FROM users u JOIN conversations c ON c.owner_id = u.id WHERE c.id = $1 FOR KEY SHARE OF u",
        task
    )
    .fetch_optional(&mut *connection)
    .await?;
    sqlx::query!(
        "SELECT s.access FROM workspace_shares s JOIN conversations c ON c.workspace_id = s.workspace_id \
         AND c.owner_id = s.user_id WHERE c.id = $1 FOR SHARE OF s",
        task
    )
    .fetch_optional(&mut *connection)
    .await?;
    refuse(connection, task).await
}

/// Holds `person`'s row until the caller's transaction ends, refusing nothing: for a write of their own that takes a
/// team's row and then stores its answer under them. In that order it would wait for a person being switched off, who
/// waits for the team (GW-I-444); so the person comes first here too.
///
/// # Errors
/// Storage failure.
pub(crate) async fn hold_person(
    connection: &mut PgConnection,
    person: Uuid,
) -> Result<(), GatewayError> {
    sqlx::query!("SELECT id FROM users WHERE id = $1 FOR KEY SHARE", person)
        .fetch_optional(connection)
        .await?;
    Ok(())
}

/// Refuses unless `task` may run now, holding nothing.
///
/// # Errors
/// [`MayNot::refusal`]; `404` for an unknown task; storage failure.
pub(crate) async fn refuse(connection: &mut PgConnection, task: Uuid) -> Result<(), GatewayError> {
    match why_not(connection, task).await? {
        Some(reason) => Err(reason.refusal()),
        None => Ok(()),
    }
}
