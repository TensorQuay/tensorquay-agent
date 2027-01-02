//! Which runtime answers for a block-image workspace (ADR-0030 D1). A live sandbox that mounts the workspace answers:
//! the task's own, else the lease holder's. Without one, the task's owner starts it through the ordinary admission (it
//! idles out as usual); anyone else is refused, so a read share never starts another person's sandbox.
use std::time::Duration;

use tqa_sandbox::ReadinessSource as _;
use tqa_types::ConversationId;

use crate::{GatewayError, app::State, auth::User, workspaces::may_run};

/// How often a starting sandbox's link is looked for.
const POLL: Duration = Duration::from_millis(50);

/// How often a files request waiting for a place asks again.
const ROOM_POLL: Duration = Duration::from_millis(500);

/// A live sandbox's runtime that mounts `workspace`, the workspace of task `id`: the task's own, else the lease
/// holder's; `None` when no sandbox on it is ready.
///
/// # Errors
/// Store failures.
pub(super) async fn live(
    state: &State,
    id: &ConversationId,
    workspace: uuid::Uuid,
) -> Result<Option<ConversationId>, GatewayError> {
    let task = crate::conversations::uuid(id)?;
    // Only a sandbox whose own person may still edit the workspace answers for its files (GW-I-461).
    let (held, refused) = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        let held = crate::manager::lease::held(&mut connection, &[workspace]).await?;
        let mut tasks: Vec<uuid::Uuid> = held.iter().map(|lease| lease.holder).collect();
        tasks.push(task);
        let refused = may_run::refused(&mut connection, &tasks).await?;
        Ok((held, refused))
    })
    .await?;
    let may_answer = |task: uuid::Uuid| refused.iter().all(|(refused, _)| *refused != task);
    if may_answer(task) && state.links.is_ready(id).await {
        return Ok(Some(id.clone()));
    }
    for lease in held.into_iter().filter(|lease| may_answer(lease.holder)) {
        let holder: ConversationId = lease
            .holder
            .to_string()
            .parse()
            .map_err(|_| GatewayError::Io)?;
        if state.links.is_ready(&holder).await {
            return Ok(Some(holder));
        }
    }
    Ok(None)
}

/// The conversation whose runtime answers for `workspace`, the workspace of task `id`. Only with `start` may the
/// caller's own sandbox be started; a caller inside a transaction that holds the task's row must not start it, nor does
/// a page that shows a file by itself (`if_awake`, GW-I-598). Every caller is a person's request, so the workspace's kept
/// uploads go in first (ADR-0030's amendment of 6 Dec 2026), whoever started the sandbox.
///
/// # Errors
/// `409 sandbox_not_ready` when no sandbox is live and none may be started, or it did not become ready in time;
/// `409 workspace_editor_needed` when none is live and the task's person may not edit the workspace: someone who may
/// has to run a task on it first;
/// `429 busy` when no place came within [`start_wait`]; store failures.
pub(super) async fn runtime(
    state: &State,
    user: &User,
    id: &ConversationId,
    (workspace, start): (uuid::Uuid, bool),
) -> Result<ConversationId, GatewayError> {
    let link = match live(state, id, workspace).await? {
        Some(link) => link,
        None if edit_ended(state, id).await? => {
            return Err(GatewayError::Conflict("workspace_editor_needed"));
        }
        None if !start
            || crate::conversations::authorize(state, user, id, false)
                .await
                .is_err() =>
        {
            return Err(GatewayError::Conflict("sandbox_not_ready"));
        }
        None => started(state, id, workspace).await?,
    };
    super::kept::Keeper::of(state)
        .copy_in_for_request(workspace, &super::linked::via(state, &link))
        .await;
    Ok(link)
}

/// Whether the task's person can no longer edit its workspace.
async fn edit_ended(state: &State, id: &ConversationId) -> Result<bool, GatewayError> {
    let task = crate::conversations::uuid(id)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        let why = may_run::why_not(&mut connection, task).await?;
        Ok(why == Some(may_run::MayNot::WorkspaceEdit))
    })
    .await
}

/// How long a files request that must start its task's sandbox waits for a place, making room as queued work does,
/// before it is refused `429 busy` (ADR-0030's amendment of 6 Dec 2026, point 5): half the gateway's I/O bound, which
/// bounds the whole request, so the rest is left for the start.
pub(super) fn start_wait(state: &State) -> Duration {
    state.config.io_timeout() / 2
}

/// Starts the task's sandbox and waits for its runtime. While every place is held it asks the least recently active
/// idle sandbox to retire, as queued work does, for up to [`start_wait`]; a lease holder that becomes ready meanwhile
/// answers instead.
async fn started(
    state: &State,
    id: &ConversationId,
    workspace: uuid::Uuid,
) -> Result<ConversationId, GatewayError> {
    if state.manager.task_awaits_build(id).await? {
        return Err(GatewayError::Conflict("sandbox_not_ready"));
    }
    let waited = tokio::time::Instant::now() + start_wait(state);
    loop {
        match state.manager.start_for_files(id).await {
            Ok(()) => break,
            Err(GatewayError::Busy) if tokio::time::Instant::now() < waited => {
                if let Some(link) = live(state, id, workspace).await? {
                    return Ok(link);
                }
                state.manager.make_room_for_files(id).await?;
                tokio::select! {
                    () = tokio::time::sleep(ROOM_POLL) => {}
                    () = state.cancel.cancelled() => return Err(GatewayError::Cancelled),
                }
            }
            Err(error) => return Err(error),
        }
    }
    let deadline = tokio::time::Instant::now() + state.config.sandbox.ready();
    while tokio::time::Instant::now() < deadline {
        if state.links.is_ready(id).await {
            return Ok(id.clone());
        }
        tokio::select! {
            () = tokio::time::sleep(POLL) => {}
            () = state.cancel.cancelled() => return Err(GatewayError::Cancelled),
        }
    }
    Err(GatewayError::Conflict("sandbox_not_ready"))
}
