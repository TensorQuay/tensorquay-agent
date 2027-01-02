//! `POST /api/v1/workspaces/{id}/fork {name}`: anyone who may read a workspace copies it
//! into a new workspace of their own. The copy runs in the background (202, `forking`, then `ready` or `failed`),
//! bounded by the quota and never waiting for the write lease; a copy taken while a sandbox had the source mounted
//! is marked `consistent: false`, as files may have been mid-change. On the microVM backend the copy is of the
//! workspace's block image, never mounted or read as a filesystem (ARCHITECTURE §4.5, §4.6).
use super::{
    access,
    copy::{self, Copied, CopyError, Limits},
    endpoints::{Workspace, fetch, id},
    image_copy, valid_name,
};
use crate::{GatewayError, app::State, auth::Authz, request::ApiJson};
use axum::{
    Json,
    extract::{Path, State as AppState},
    http::StatusCode,
};
use serde::Deserialize;
use std::{sync::Arc, task::Poll};
use uuid::Uuid;

/// Directory entries one fork (or measurement) may walk.
pub(super) const MAX_ENTRIES: u64 = 1_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForkBody {
    name: String,
}

/// # Errors
/// An invalid name, `404`, `403` without access, `409 workspace_not_ready` for a source still forking,
/// `409 workspace_copy_failed` for one whose own copy failed, or a store or storage failure.
pub(crate) async fn fork(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    Path(source): Path<String>,
    ApiJson(body): ApiJson<ForkBody>,
) -> Result<(StatusCode, Json<Workspace>), GatewayError> {
    let source = id(&source)?;
    let name = valid_name(&body.name)?.to_owned();
    let fork = Uuid::now_v7();
    // A fork runs where its source does. A microVM workspace is one image file the copy creates; a Docker one is a
    // directory created now.
    let source_backend = crate::io::bounded(
        state.config.io_timeout(),
        &state.cancel,
        super::backend::of(&state.pool, source, state.config.backend),
    )
    .await?;
    let path = if source_backend == tqa_types::SandboxBackend::Firecracker {
        None
    } else {
        Some(state.storage.workspace(fork).await?)
    };
    let mut begun = false;
    let created = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        let (quota, _) = begin(
            &mut transaction,
            user.id,
            source,
            (fork, &name, super::Kind::Standard),
        )
        .await?;
        begun = true;
        transaction.commit().await?;
        Ok((
            fetch(&state, &user, fork).await?,
            crate::workspaces::quota(&state.config, quota),
        ))
    })
    .await;
    let (view, quota) = match created {
        Ok(created) => created,
        Err(error) => {
            if begun {
                // Its commit may have come through all the same: then it fails, instead of being made for ever.
                not_made(&state, fork, &error);
            } else if let Some(path) = &path {
                state.storage.remove_workspace(path).await?;
            }
            return Err(error);
        }
    };
    tracing::info!(user_id = %user.id, workspace_id = %fork, source_id = %source, "workspace fork started");
    copy(&state, (source, fork), quota).await;
    Ok((StatusCode::ACCEPTED, Json(view)))
}

/// Records `fork` as a copy of `source` being made for `owner`, in the caller's transaction, and answers the fork's
/// stored quota (its source's) and whether the copy is consistent (no sandbox had the source mounted). Any access may fork (a read share included); the copy starts with [`copy`] once the
/// transaction commits. A copy of a workspace a sandbox has mounted is marked `consistent: false`.
///
/// # Errors
/// `404`, `403` without access, `409 workspace_not_ready` for a source still forking,
/// `409 workspace_copy_failed` for one whose own copy failed, storage failure.
pub(crate) async fn begin(
    connection: &mut sqlx::PgConnection,
    owner: Uuid,
    source: Uuid,
    (fork, name, kind): (Uuid, &str, super::Kind),
) -> Result<(Option<i64>, bool), GatewayError> {
    access(connection, owner, source).await?;
    let row = sqlx::query!(
        "SELECT state, source_url, quota_bytes, backend, EXISTS(SELECT 1 FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id WHERE c.workspace_id=w.id) AS \"live!\" FROM workspaces w WHERE id=$1 FOR SHARE",
        source
    )
    .fetch_one(&mut *connection)
    .await?;
    if row.state != "ready" {
        return Err(super::not_ready(&row.state));
    }
    sqlx::query!(
        // A fork keeps its source's quota (the environment sizes design) and backend: its files are copied as they
        // are stored, a folder or an image (ADR-0006's amendment of 29 Nov 2026).
        "INSERT INTO workspaces (id, owner_id, name, source_url, state, forked_from, fork_consistent, quota_bytes, kind, backend) VALUES ($1,$2,$3,$4,'forking',$5,$6,$7,$8,$9)",
        fork, owner, name, row.source_url, source, !row.live, row.quota_bytes, kind.as_str(), row.backend
    )
    .execute(&mut *connection)
    .await?;
    Ok((row.quota_bytes, !row.live))
}

/// Copies `source` into `fork` in the background, as the fork route does, then marks the fork `ready` or `failed`. It
/// stands in the line of copies from here on, `forking` until its outcome is stored. The fork is stored already, so nothing
/// that goes wrong here is the caller's: the fork fails, and whoever waits for it is told.
pub(crate) async fn copy(state: &Arc<State>, (source, fork): (Uuid, Uuid), quota: u64) {
    let making = state.copies.takes(fork);
    let asked = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let backend = super::backend::of(&state.pool, fork, state.config.backend).await?;
        let person = sqlx::query_scalar!("SELECT owner_id FROM workspaces WHERE id = $1", fork)
            .fetch_one(&state.pool)
            .await?;
        Ok((backend, person))
    })
    .await;
    let (backend, person) = match asked {
        Ok(asked) => asked,
        Err(error) => return not_made(state, fork, &error),
    };
    let mut place = Box::pin(state.copies.place(person));
    // Asked for now, so the order is the callers', not the background tasks'.
    let first = futures::poll!(place.as_mut());
    let owned = state.clone();
    state.tasks.spawn(async move {
        let place = match first {
            Poll::Ready(place) => place,
            Poll::Pending => tokio::select! {
                // Not begun: the next start marks it failed.
                () = owned.cancel.cancelled() => return,
                place = place.as_mut() => place,
            },
        };
        let copied = if still_wanted(&owned, fork).await {
            copied(&owned, (source, fork), quota, backend).await
        } else {
            None
        };
        finish(&owned, fork, copied).await;
        // Held until the outcome is stored, so the next one's person sees this one's end first.
        drop(place);
        drop(making);
    });
}

/// Marks `fork` failed in the background: it is stored, and `error` kept its copy from beginning.
pub(crate) fn not_made(state: &Arc<State>, fork: Uuid, error: &GatewayError) {
    tracing::warn!(workspace_id = %fork, code = error.code(), "workspace fork not begun");
    let making = state.copies.takes(fork);
    let owned = state.clone();
    state.tasks.spawn(async move {
        finish(&owned, fork, None).await;
        drop(making);
    });
}

/// Ends a fork that is stored as being made and that this server doesn't make. One try: the sweep that asks comes again, and
/// the other helpers don't wait for this one.
pub(crate) async fn given_up(state: &State, fork: Uuid) {
    tracing::warn!(workspace_id = %fork, "nobody makes this workspace fork; it fails");
    match record(state, fork, None).await {
        Ok(stored) => ended(state, fork, (None, stored)).await,
        Err(error) => {
            tracing::warn!(workspace_id = %fork, code = error.code(), "workspace fork outcome not recorded; the sweep tries again");
        }
    }
}

/// Whether `fork` is still being made: a helper's copy goes with its task, also while it waits.
async fn still_wanted(state: &State, fork: Uuid) -> bool {
    let now = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(
            sqlx::query_scalar!("SELECT state FROM workspaces WHERE id = $1", fork)
                .fetch_optional(&state.pool)
                .await?,
        )
    })
    .await;
    // A store that can't say changes nothing: the copy is made, and its outcome is stored if it can be.
    now.map_or(true, |now| now.as_deref() == Some("forking"))
}

/// Makes the copy: its bytes, or `None` for one that failed, which is logged.
async fn copied(
    state: &State,
    (source, fork): (Uuid, Uuid),
    quota: u64,
    backend: tqa_types::SandboxBackend,
) -> Option<u64> {
    let copied = if backend == tqa_types::SandboxBackend::Firecracker {
        image_copied(state, (source, fork)).await?.map(|made| {
            made.map(|bytes| Copied {
                bytes,
                ..Copied::default()
            })
        })
    } else {
        let (from, to) = (
            state.storage.workspace_path(source),
            state.storage.workspace_path(fork),
        );
        let limits = Limits {
            bytes: quota,
            entries: MAX_ENTRIES,
        };
        tokio::task::spawn_blocking(move || copy::copy_tree(&from, &to, limits)).await
    };
    match copied {
        Ok(Ok(Copied {
            bytes,
            left_out,
            no_permissions,
        })) => {
            left_out.log(fork);
            if no_permissions {
                tracing::warn!(workspace_id = %fork, "a workspace's copy is on a disk that keeps no permissions");
            }
            super::left_out::note(fork, left_out);
            Some(bytes)
        }
        Ok(Err(error)) => {
            let reason = if matches!(error, CopyError::Exceeded) {
                super::line::note_cut(fork, super::line::Cut::TooLarge);
                "quota"
            } else {
                "io"
            };
            let errno = match &error {
                CopyError::Io(error) => error.raw_os_error(),
                CopyError::Exceeded => None,
            };
            tracing::warn!(workspace_id = %fork, reason, errno, "workspace fork failed");
            None
        }
        Err(_) => None,
    }
}

/// Copies the source's image into the fork's (ARCHITECTURE §4.6), after the uploads the gateway keeps for the source, as
/// `uploads/` goes with a folder's: first, so one copied into the source meanwhile is in its image when that is copied (at
/// worst in the fork twice, the second under the next free name), never in neither. `None` when those can't be copied. The
/// image's own size bounds the copy, never the workspace's quota: what an image takes doesn't fall when files are freed.
async fn image_copied(
    state: &State,
    (source, fork): (Uuid, Uuid),
) -> Option<Result<Result<u64, CopyError>, tokio::task::JoinError>> {
    let ready = async {
        crate::files::kept::Keeper::of(state)
            .copy_to_fork(source, fork)
            .await?;
        Ok::<_, GatewayError>((
            state.storage.workspace_image(source).await?,
            state.storage.workspace_image(fork).await?,
        ))
    };
    let (from, to) = match ready.await {
        Ok(ready) => ready,
        Err(error) => {
            tracing::warn!(workspace_id = %fork, code = error.code(), "kept uploads not copied to a fork");
            return None;
        }
    };
    // A workspace never started has no image yet: the fork is empty, and its first start creates one.
    let copied = tokio::task::spawn_blocking(move || {
        image_copy::copy_image(&from, &to, u64::MAX).map(|allocated| allocated.unwrap_or(0))
    });
    Some(copied.await)
}

/// Records the copy's outcome, however long that takes, then does what waits for it.
async fn finish(state: &State, fork: Uuid, copied: Option<u64>) {
    if let Some(stored) = recorded(state, fork, copied).await {
        ended(state, fork, (copied, stored)).await;
    }
}

/// After the outcome is stored: removes what a failed copy left, then starts an agent team member waiting on this copy (ADR-0034): its first turn
/// goes now, or it fails with a notice to its lead; a brought-back helper's fresh copy then decides its old one.
async fn ended(state: &State, fork: Uuid, (copied, stored): (Option<u64>, bool)) {
    if copied.is_none()
        && let Err(error) = clear(state, fork, stored).await
    {
        tracing::warn!(workspace_id = %fork, code = error.code(), "what a failed workspace fork left wasn't removed");
    }
    if let Err(error) = crate::teams::first_turn::copy_ended(state, fork).await {
        tracing::warn!(workspace_id = %fork, code = error.code(), "a helper's first turn wasn't sent after its copy");
    }
    // A brought-back helper's fresh copy decides the copy it replaces (GW-I-553).
    if let Err(error) = crate::teams::bring_back::fresh_copy_ended(state, fork).await {
        tracing::warn!(workspace_id = %fork, code = error.code(), "a replaced copy wasn't decided, for the sweep");
    }
}

/// The waits, in seconds, between the tries to store an outcome; the last one again and again.
const AGAIN: [u64; 4] = [1, 2, 5, 10];

/// Records the copy's outcome, however often that takes: nothing else would end the fork before the next start (GW-I-696).
/// Answers whether the fork was still there; `None` when the server stops first, whose next start marks the fork failed.
async fn recorded(state: &State, fork: Uuid, copied: Option<u64>) -> Option<bool> {
    let mut tries = 0;
    loop {
        let error = match record(state, fork, copied).await {
            Ok(stored) => return Some(stored),
            Err(error) => error,
        };
        let wait = AGAIN[tries.min(AGAIN.len() - 1)];
        tries += 1;
        tracing::warn!(workspace_id = %fork, code = error.code(), wait, "workspace fork outcome not recorded; trying again");
        tokio::select! { biased;
            () = state.cancel.cancelled() => return None,
            () = tokio::time::sleep(std::time::Duration::from_secs(wait)) => {}
        }
    }
}

async fn record(state: &State, fork: Uuid, copied: Option<u64>) -> Result<bool, GatewayError> {
    let outcome = if copied.is_some() { "ready" } else { "failed" };
    let size = copied.map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX));
    let stored = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let done = sqlx::query!(
            "UPDATE workspaces SET state=$2, size_bytes=COALESCE($3,size_bytes), \
             size_measured_at=CASE WHEN $3::bigint IS NULL THEN size_measured_at ELSE CURRENT_TIMESTAMP END, \
             updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND state='forking'",
            fork,
            outcome,
            size
        )
        .execute(&state.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    })
    .await?;
    tracing::info!(workspace_id = %fork, size_bytes = size, outcome, "workspace fork ended");
    Ok(stored)
}

/// Nothing is left behind of a failed copy, once it is stored as failed: a removal may take long or fail. A directory
/// fork that is still `there` keeps its empty directory for a later delete; an image fork never had one.
async fn clear(state: &State, fork: Uuid, there: bool) -> Result<(), GatewayError> {
    state.storage.remove_workspace_tree(fork).await?;
    if there
        && super::backend::of(&state.pool, fork, state.config.backend).await?
            == tqa_types::SandboxBackend::Docker
    {
        state.storage.workspace(fork).await?;
    }
    Ok(())
}
