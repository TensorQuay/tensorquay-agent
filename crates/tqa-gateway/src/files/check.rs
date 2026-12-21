//! The message endpoint's attachment check: a message names only uploaded files of its task's workspace.
use super::path::{self, WorkspacePath};
use crate::{GatewayError, app::State, auth::User};
use std::os::fd::AsFd;
use tqa_types::ConversationId;

/// Each attachment must name an existing regular file under the task's workspace `uploads/`, reached without a
/// link; checked before the message is stored. On a microVM workspace an upload the gateway keeps needs no sandbox
/// (ADR-0030's amendment of 6 Dec 2026); any other attachment is checked by a live sandbox's runtime (ADR-0030), under
/// the name the runtime stored a kept upload as. None is started here: [`prepare_attachments`] starts one first. The
/// caller checks before its transaction, never while it holds the task's row: the runtime's events wait for that row,
/// and its answer waits behind them on the link (GW-I-552).
///
/// # Errors
/// `400 attachment_missing`, the workspace access errors of the file routes, `409 sandbox_not_ready` on a microVM
/// workspace without a live sandbox when an attachment is not kept, host I/O failures.
pub(crate) async fn check_attachments(
    state: &State,
    user: &User,
    id: &ConversationId,
    attachments: &[String],
) -> Result<(), GatewayError> {
    if attachments.is_empty() {
        return Ok(());
    }
    let paths = attachments
        .iter()
        .map(|reference| {
            reference
                .strip_prefix("uploads/")
                .filter(|name| !name.contains('/'))
                .ok_or(GatewayError::AttachmentMissing)
                .and_then(|_| {
                    WorkspacePath::parse(reference).map_err(|_| GatewayError::AttachmentMissing)
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let workspace = super::endpoints::access(state, user.id, id, false).await?;
    if workspace.block_images() {
        let (kept, aliases) = super::kept::Keeper::of(state).names(workspace.id).await?;
        let mut inside = attachments
            .iter()
            .filter(|reference| !kept_name(reference, &kept))
            .cloned()
            .collect::<Vec<_>>();
        if inside.is_empty() {
            return Ok(());
        }
        super::kept::follow(&mut inside, &aliases);
        let paths = inside
            .iter()
            .map(|reference| {
                WorkspacePath::parse(reference).map_err(|_| GatewayError::AttachmentMissing)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let Some(link) = super::holder::live(state, id, workspace.id).await? else {
            return Err(GatewayError::Conflict("sandbox_not_ready"));
        };
        return if super::linked::all_files(state, &link, &paths).await? {
            Ok(())
        } else {
            Err(GatewayError::AttachmentMissing)
        };
    }
    let root = state.storage.workspace(workspace.id).await?;
    super::endpoints::blocking(move || {
        let root = match path::open_root(&root) {
            Ok(root) => root,
            Err(GatewayError::NotFound) => return Err(GatewayError::AttachmentMissing),
            Err(error) => return Err(error),
        };
        for path in &paths {
            match path::open_file(root.as_fd(), path) {
                Ok(_) => {}
                Err(GatewayError::NotFound | GatewayError::PathInvalid) => {
                    return Err(GatewayError::AttachmentMissing);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    })
    .await
}

/// For a microVM workspace, makes sure a runtime can answer a message's attachment check before the action's
/// transaction takes the task's row: the owner's sandbox is started here when none is live (ADR-0030); a Docker
/// workspace's folder needs nothing. Best effort: a failure leaves the check itself to answer, after the replay
/// lookup, so a replayed key keeps its first answer.
pub(crate) async fn prepare_attachments(
    state: &State,
    user: &User,
    id: &ConversationId,
    attachments: &[String],
) {
    if attachments.is_empty() || !on_microvm(state, id).await {
        return;
    }
    // Uploads the gateway keeps need no sandbox for the check: the message then waits for a place like any other.
    if let Ok(workspace) = super::endpoints::access(state, user.id, id, false).await
        && let Ok((kept, _)) = super::kept::Keeper::of(state).names(workspace.id).await
        && attachments
            .iter()
            .all(|reference| kept_name(reference, &kept))
    {
        return;
    }
    if let Err(error) = super::endpoints::tree(state, user, id, (true, false)).await {
        tracing::debug!(
            code = error.code(),
            "no runtime for the attachment check yet"
        );
    }
}

/// Whether the task runs on a microVM workspace (its recorded backend), read without touching the workspace.
async fn on_microvm(state: &State, id: &ConversationId) -> bool {
    let Ok(conversation) = crate::conversations::uuid(id) else {
        return false;
    };
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT backend FROM conversations WHERE id=$1",
            conversation
        )
        .fetch_optional(&state.pool)
        .await?)
    })
    .await
    .ok()
    .flatten()
    .is_some_and(|backend| backend == "firecracker")
}

/// Whether `reference` names one of the kept uploads.
fn kept_name(reference: &str, kept: &std::collections::BTreeSet<String>) -> bool {
    reference
        .strip_prefix(&format!("{}/", super::upload::DIRECTORY))
        .is_some_and(|name| kept.contains(name))
}
