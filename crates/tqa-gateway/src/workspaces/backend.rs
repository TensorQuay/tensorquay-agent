//! Where a workspace's tasks run (ADR-0006's amendment of 29 Nov 2026): in Docker containers or in microVMs. A
//! workspace's storage follows its backend (a host folder, or an ext4 image only a microVM mounts) and several tasks use
//! it in turn, so the workspace records its backend when it is made and keeps it (migration 0112). A task runs on its
//! workspace's backend; a fork or a helper's copy takes its source's.
//!
//! New workspaces take the installation's choice: an administrator's on Settings › Environments, else the
//! configuration's `[runtime] backend`. A workspace made for the Desktop environment is always a Docker one, because
//! the Desktop runs only in containers (ADR-0039 section 10).
use crate::GatewayError;
use sqlx::PgConnection;
use tqa_types::SandboxBackend;
use uuid::Uuid;

/// A backend's stored name, as the `backend` columns hold it.
pub(crate) const fn name(backend: SandboxBackend) -> &'static str {
    match backend {
        SandboxBackend::Firecracker => "firecracker",
        _ => "docker",
    }
}

/// The backend a stored name means; `None` for any other text.
pub(crate) fn parse(name: &str) -> Option<SandboxBackend> {
    match name {
        "docker" => Some(SandboxBackend::Docker),
        "firecracker" => Some(SandboxBackend::Firecracker),
        _ => None,
    }
}

/// A workspace's stored backend. A workspace from before migration 0112 that no task had used has none until the
/// gateway's start fills it ([`fill`]); it runs on the configured backend, as it always did.
fn stored(value: Option<&str>, configured: SandboxBackend) -> Result<SandboxBackend, GatewayError> {
    value.map_or(Ok(configured), |name| {
        parse(name).ok_or(GatewayError::Configuration(
            "a workspace records an unknown sandbox backend",
        ))
    })
}

/// Gives every workspace without a backend the configured one, before the gateway serves: those are the workspaces
/// an earlier release made that no task had used yet, and they ran on the one backend that release had.
///
/// # Errors
/// Storage failure.
pub(crate) async fn fill(
    executor: impl sqlx::PgExecutor<'_>,
    configured: SandboxBackend,
) -> Result<u64, GatewayError> {
    let filled = sqlx::query!(
        "UPDATE workspaces SET backend=$1 WHERE backend IS NULL",
        name(configured)
    )
    .execute(executor)
    .await?
    .rows_affected();
    if filled > 0 {
        tracing::info!(
            workspaces = filled,
            backend = name(configured),
            "workspaces without a recorded backend took the configured one"
        );
    }
    Ok(filled)
}

/// The administrators' choice for new workspaces, when one is saved (`None`: the configuration's applies).
///
/// # Errors
/// Storage failure, or a stored name this gateway doesn't know.
pub(crate) async fn chosen(
    connection: &mut PgConnection,
) -> Result<Option<SandboxBackend>, GatewayError> {
    let row =
        sqlx::query_scalar!("SELECT default_backend FROM sandbox_backend_settings WHERE id=1")
            .fetch_optional(&mut *connection)
            .await?
            .flatten();
    row.as_deref()
        .map(|name| {
            parse(name).ok_or(GatewayError::Configuration(
                "the saved sandbox backend is unknown",
            ))
        })
        .transpose()
}

/// Whether tasks start in microVMs here: new workspaces run there, or one that isn't deleted already does. A workspace
/// keeps its backend when an administrator goes back to Docker, so its tasks still need their environments' root
/// filesystems (GW-I-468).
///
/// # Errors
/// As [`chosen`].
pub(crate) async fn microvms_used(
    connection: &mut PgConnection,
    configured: SandboxBackend,
) -> Result<bool, GatewayError> {
    let default = chosen(connection).await?.unwrap_or(configured);
    if default == SandboxBackend::Firecracker {
        return Ok(true);
    }
    let used = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM workspaces WHERE backend='firecracker' AND state<>'deleted') AS \"used!\""
    )
    .fetch_one(connection)
    .await?;
    Ok(used)
}

/// Where a new workspace runs: Docker for the Desktop environment (refused where Docker doesn't run: an installation
/// of microVMs alone); otherwise the administrators' choice, else the configuration's.
///
/// # Errors
/// `409 desktop_needs_docker` for a Desktop where Docker doesn't run, as [`chosen`].
pub(crate) async fn for_new(
    connection: &mut PgConnection,
    here: Here,
    desktop: bool,
) -> Result<SandboxBackend, GatewayError> {
    if desktop {
        return desktop_backend(here.docker_runs);
    }
    let wanted = chosen(connection).await?.unwrap_or(here.configured);
    let placed = place(wanted, here);
    if placed != wanted {
        tracing::warn!(
            wanted = name(wanted),
            placed = name(placed),
            "a new workspace runs where its tasks can start now"
        );
    }
    Ok(placed)
}

/// What decides where a new workspace runs, beside the saved choice: this computer now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Here {
    pub(crate) configured: SandboxBackend,
    pub(crate) docker_runs: bool,
    /// Whether microVMs run here and the workspace's environment has a root filesystem built (or it can't be told now),
    /// or is about to: its tasks wait for that build (GW-I-745), and the workspace stays where it was wanted.
    pub(crate) microvm_ready: bool,
}

/// Reads [`Here`] for a workspace of the environment pinned as `image`.
pub(crate) async fn here(state: &crate::app::State, image: &str) -> Here {
    let manager = &state.manager;
    let microvm_runs = manager.backend_ready(SandboxBackend::Firecracker).is_ok();
    // Whether a build is on disk, unverified: cheap, so a new task never waits on hashing an image. An outdated build
    // counts as there; the page offers to build it again.
    let built = if microvm_runs {
        manager.rootfs_built(image).await
    } else {
        None
    };
    Here {
        configured: state.config.backend,
        docker_runs: manager.backend_ready(SandboxBackend::Docker).is_ok(),
        microvm_ready: startable(
            microvm_runs,
            built,
            built == Some(false) && manager.rootfs_awaited(image).await,
        ),
    }
}

/// Whether a new workspace's tasks can start in microVMs: these run here, and the environment's root filesystem is
/// `built` (`None`: can't be told now) or on its way, for which its tasks wait (GW-I-745).
const fn startable(runs: bool, built: Option<bool>, awaited: bool) -> bool {
    runs && (awaited || !matches!(built, Some(false)))
}

/// The wanted backend where its tasks can start now, else the other one where they can: a workspace keeps its backend
/// for good, so one made where nothing can start its tasks (microVMs not ready, or its environment without a root
/// filesystem yet) would never run.
const fn place(wanted: SandboxBackend, here: Here) -> SandboxBackend {
    match wanted {
        SandboxBackend::Firecracker if !here.microvm_ready && here.docker_runs => {
            SandboxBackend::Docker
        }
        SandboxBackend::Docker if !here.docker_runs => SandboxBackend::Firecracker,
        other => other,
    }
}

/// A new Desktop workspace's backend: Docker, where Docker runs.
///
/// # Errors
/// `409 desktop_needs_docker` on an installation of microVMs alone.
fn desktop_backend(docker_runs: bool) -> Result<SandboxBackend, GatewayError> {
    if docker_runs {
        Ok(SandboxBackend::Docker)
    } else {
        Err(GatewayError::Conflict("desktop_needs_docker"))
    }
}

/// A workspace's backend.
///
/// # Errors
/// `404` for a workspace that doesn't exist, storage failure.
pub(crate) async fn of(
    executor: impl sqlx::PgExecutor<'_>,
    workspace: Uuid,
    configured: SandboxBackend,
) -> Result<SandboxBackend, GatewayError> {
    let row = sqlx::query_scalar!("SELECT backend FROM workspaces WHERE id=$1", workspace)
        .fetch_optional(executor)
        .await?
        .ok_or(GatewayError::NotFound)?;
    stored(row.as_deref(), configured)
}

/// Whether a task of an environment declaring `desktop` may run on a workspace of `backend`: only in Docker.
///
/// # Errors
/// `409 desktop_needs_docker` for a microVM workspace.
pub(crate) fn admits_desktop(backend: SandboxBackend, desktop: bool) -> Result<(), GatewayError> {
    if desktop && backend == SandboxBackend::Firecracker {
        return Err(GatewayError::Conflict("desktop_needs_docker"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod tests;
