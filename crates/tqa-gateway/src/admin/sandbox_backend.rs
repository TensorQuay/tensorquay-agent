//! `/api/v1/admin/sandbox-backend` (ADR-0006's amendment of 29 Nov 2026): where new workspaces' tasks run, in Docker
//! containers or in microVMs; whether each backend is ready on this computer and, for microVMs, each environment's root
//! filesystem; and how many workspaces run on each. The administrators' choice is one versioned row (migration 0112),
//! audited under `sandboxes`. Existing workspaces keep the backend they were made with.
use super::{keyed, require_admin};
use crate::{
    GatewayError, InvalidReason,
    app::State,
    auth::Authz,
    settings::{Change, audit},
    workspaces::backend::{name, parse},
};
use axum::{
    Json,
    body::Bytes,
    extract::State as AppState,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::sync::Arc;
use tqa_types::SandboxBackend;

/// The most environments whose root filesystem one answer reads.
const MAX_ENVIRONMENTS: usize = 64;

/// The answer: the choice, each backend's readiness, the environments' root filesystems and the workspaces.
#[derive(Debug, Serialize)]
struct View {
    /// Where new workspaces run now: the administrators' choice, else the configuration's.
    default: &'static str,
    /// The administrators' saved choice; `null` follows the configuration.
    chosen: Option<&'static str>,
    /// The configuration's `[runtime] backend`.
    configured: &'static str,
    version: i64,
    docker: Readiness,
    firecracker: Readiness,
    /// Each offered environment's microVM root filesystem, read when microVMs are ready (empty otherwise).
    environments: Vec<Environment>,
    /// The workspaces on each backend.
    workspaces: Counts,
}

/// Whether a backend can start sandboxes here, and why not.
#[derive(Debug, Serialize)]
struct Readiness {
    ready: bool,
    /// `not_configured`, `not_running`, `kvm`, `vmm_image`, `kernel`, `tun`, `network`, `storage`, `engine`,
    /// `settings` or `other`; `null` when ready.
    reason: Option<&'static str>,
}

#[derive(Debug, Serialize)]
struct Environment {
    /// Its image's pin, which a build is asked for by; never in the answer.
    #[serde(skip)]
    image: String,
    name: String,
    display_name: String,
    /// `ready`, `building`, `failed` (the last build), `missing`, `outdated`, `mismatch`, `foreign`, `ambiguous` or
    /// `unknown` (it couldn't be read).
    rootfs: &'static str,
}

#[derive(Debug, Serialize)]
struct Counts {
    docker: i64,
    firecracker: i64,
}

/// A write: the choice (`null` follows the configuration) and the version read.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Write {
    default: Option<String>,
    version: i64,
}

/// `GET /api/v1/admin/sandbox-backend`.
///
/// # Errors
/// `403` for anyone but an administrator, store failure.
pub(crate) async fn get(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
) -> Result<Response, GatewayError> {
    require_admin(&user)?;
    let (chosen, version, workspaces) =
        crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
            let mut connection = state.pool.acquire().await?;
            let (chosen, version) = read(&mut connection, false).await?;
            Ok((chosen, version, counts(&mut connection).await?))
        })
        .await?;
    let host = host(&state).await;
    Ok(Json(view(&state, host, (chosen, version), workspaces)).into_response())
}

/// `PUT /api/v1/admin/sandbox-backend` `{default, version}`: where new workspaces run (`docker`, `firecracker`, or
/// `null` to follow the configuration), with the version read.
///
/// # Errors
/// `400 invalid_request` naming the field, `403`, `409 conflict` for a version that is no longer current, `409
/// backend_not_ready` for a backend that can't start sandboxes here, `422` for a reused key, store failure.
pub(crate) async fn put(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, GatewayError> {
    require_admin(&user)?;
    let (write, wanted) = parse_write(&body)?;
    let request = serde_json::to_value(&write)?;
    let keyed = keyed(
        &headers,
        user.id,
        "PUT /api/v1/admin/sandbox-backend".to_owned(),
        &request,
    )?;
    // This computer's side of the answer, read before the transaction: a root filesystem's read can take its own whole
    // bound, which inside the write's would roll the choice back.
    let here = host(&state).await;
    let written = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        if let Some(keyed) = &keyed
            && let Some((_, cached)) = keyed.begin(&state, &mut transaction).await?
        {
            return Ok(Err(cached));
        }
        // A fresh choice must be able to start where new workspaces will run; following the configuration always
        // can (the configured backend connected, or the gateway wouldn't run).
        if let Some(backend) = wanted
            && ready(&state, backend).is_err()
        {
            return Err(GatewayError::Conflict("backend_not_ready"));
        }
        let (before, version) = read(&mut transaction, true).await?;
        if version != write.version {
            return Err(GatewayError::Conflict("conflict"));
        }
        let after = sqlx::query_scalar!(
            "UPDATE sandbox_backend_settings SET default_backend=$1, version=version+1, \
             updated_at=CURRENT_TIMESTAMP WHERE id=1 RETURNING version",
            wanted.map(name)
        )
        .fetch_one(&mut *transaction)
        .await?;
        audit(
            &mut transaction,
            &Change {
                area: "sandboxes",
                actor: Some(user.id),
                item: "backend",
                action: "replace",
                before: Some(version),
                after: Some(after),
                value_changed: before != wanted,
            },
        )
        .await?;
        let workspaces = counts(&mut transaction).await?;
        let answer = serde_json::to_value(view(&state, here, (wanted, after), workspaces))?;
        if let Some(keyed) = &keyed {
            keyed
                .record(&mut transaction, StatusCode::OK, &answer)
                .await?;
        }
        transaction.commit().await?;
        tracing::info!(
            user_id = %user.id,
            backend = wanted.map_or("configured", name),
            "where new workspaces run was changed"
        );
        Ok(Ok(answer))
    })
    .await?;
    let fresh = written.is_ok();
    let (Ok(answer) | Err(answer)) = written;
    // MicroVMs chosen: every environment not ready for them is built in the background, said by the next read.
    if fresh {
        crate::environments::rootfs_builds::when_microvms_are_the_default(&state);
    }
    Ok((StatusCode::OK, Json(answer)).into_response())
}

/// `POST /api/v1/admin/sandbox-backend/rootfs`: builds every offered environment's microVM root filesystem that isn't
/// ready, in the background, one at a time; the answer says what is building.
///
/// # Errors
/// `403` for anyone but an administrator, `409 backend_not_ready` while microVMs don't run here, store failure.
pub(crate) async fn build(
    AppState(state): AppState<Arc<State>>,
    Authz(user): Authz,
) -> Result<Response, GatewayError> {
    require_admin(&user)?;
    if ready(&state, SandboxBackend::Firecracker).is_err() {
        return Err(GatewayError::Conflict("backend_not_ready"));
    }
    // One round of reads: the environments' state now, then a build for each one not ready, said as building.
    let mut here = host(&state).await;
    let missing: Vec<String> = here
        .environments
        .iter()
        .filter(|item| !matches!(item.rootfs, "ready" | "building"))
        .map(|item| item.image.clone())
        .collect();
    let started = crate::environments::rootfs_builds::start(&state, missing.clone());
    for item in &mut here.environments {
        if missing.contains(&item.image)
            && state.rootfs_builds.of(&item.image)
                == Some(crate::environments::rootfs_builds::Build::Building)
        {
            item.rootfs = "building";
        }
    }
    tracing::info!(user_id = %user.id, started, "microVM root filesystem builds asked for");
    let (chosen, version, workspaces) =
        crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
            let mut connection = state.pool.acquire().await?;
            let (chosen, version) = read(&mut connection, false).await?;
            Ok((chosen, version, counts(&mut connection).await?))
        })
        .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(view(
            &state,
            host(&state).await,
            (chosen, version),
            workspaces,
        )),
    )
        .into_response())
}

/// The saved choice and its version (the migration writes the row), locked for a write when `lock`.
async fn read(
    connection: &mut PgConnection,
    lock: bool,
) -> Result<(Option<SandboxBackend>, i64), GatewayError> {
    let row = if lock {
        sqlx::query!(
            "SELECT default_backend, version FROM sandbox_backend_settings WHERE id=1 FOR UPDATE"
        )
        .fetch_optional(&mut *connection)
        .await?
        .map(|row| (row.default_backend, row.version))
    } else {
        sqlx::query!("SELECT default_backend, version FROM sandbox_backend_settings WHERE id=1")
            .fetch_optional(&mut *connection)
            .await?
            .map(|row| (row.default_backend, row.version))
    };
    let (chosen, version) = row.unwrap_or((None, 0));
    Ok((chosen.as_deref().and_then(parse), version))
}

async fn counts(connection: &mut PgConnection) -> Result<Counts, GatewayError> {
    let row = sqlx::query!(
        "SELECT count(*) FILTER (WHERE backend='firecracker') AS \"firecracker!\", \
         count(*) FILTER (WHERE backend IS DISTINCT FROM 'firecracker') AS \"docker!\" \
         FROM workspaces WHERE state<>'deleted'"
    )
    .fetch_one(&mut *connection)
    .await?;
    Ok(Counts {
        docker: row.docker,
        firecracker: row.firecracker,
    })
}

/// Whether sandboxes of `backend` can start here.
fn ready(state: &State, backend: SandboxBackend) -> Result<(), &'static str> {
    state.manager.backend_ready(backend)
}

/// What the answer says about this computer: each backend's readiness and the environments' root filesystems. Read
/// before any transaction: each root filesystem's read has its own bound, and a cold one hashes its whole image.
struct Host {
    docker: Readiness,
    firecracker: Readiness,
    environments: Vec<Environment>,
}

async fn host(state: &State) -> Host {
    let readiness = |backend| {
        let outcome = ready(state, backend);
        Readiness {
            ready: outcome.is_ok(),
            reason: outcome.err(),
        }
    };
    let firecracker = readiness(SandboxBackend::Firecracker);
    let environments = if firecracker.ready {
        rootfs(state).await
    } else {
        Vec::new()
    };
    Host {
        docker: readiness(SandboxBackend::Docker),
        firecracker,
        environments,
    }
}

fn view(
    state: &State,
    host: Host,
    (chosen, version): (Option<SandboxBackend>, i64),
    workspaces: Counts,
) -> View {
    View {
        default: name(chosen.unwrap_or(state.config.backend)),
        chosen: chosen.map(name),
        configured: name(state.config.backend),
        version,
        docker: host.docker,
        firecracker: host.firecracker,
        environments: host.environments,
        workspaces,
    }
}

/// Each offered environment's microVM root filesystem, read through the microVM backend; `unknown` for one that
/// couldn't be read in time.
async fn rootfs(state: &State) -> Vec<Environment> {
    let snapshot = state.settings.current();
    // The Desktop runs only in Docker: it never needs, nor gets, a microVM root filesystem.
    let templates: Vec<_> = crate::environments::listed(&snapshot)
        .into_iter()
        .filter(|template| !crate::environments::desktop(template))
        .take(MAX_ENVIRONMENTS)
        .collect();
    // In parallel: a cold read hashes a whole image, so one after another would add them up.
    let reads = futures::future::join_all(templates.iter().map(|template| {
        let image = template.environment().digest.clone();
        async move {
            let rootfs = match state.manager.rootfs_status(&image).await {
                Some("ready") => "ready",
                other => match state.rootfs_builds.of(&image) {
                    Some(crate::environments::rootfs_builds::Build::Building) => "building",
                    Some(crate::environments::rootfs_builds::Build::Failed) => "failed",
                    None => other.unwrap_or("unknown"),
                },
            };
            (image, rootfs)
        }
    }))
    .await;
    templates
        .into_iter()
        .zip(reads)
        .map(|(template, (image, rootfs))| Environment {
            image,
            name: template.name().to_owned(),
            display_name: template.display_name().to_owned(),
            rootfs,
        })
        .collect()
}

/// The write and the backend it names: `default` required (`null` follows the configuration), the version not negative.
///
/// # Errors
/// `400 invalid_request` naming the field.
fn parse_write(body: &[u8]) -> Result<(Write, Option<SandboxBackend>), GatewayError> {
    let fields: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(body).map_err(|_| invalid("body", InvalidReason::BodyInvalid))?;
    // `default` is required: a body without it never clears a saved choice by accident (`null` does, said as such).
    if !fields.contains_key("default") {
        return Err(invalid("default", InvalidReason::ValueEmpty));
    }
    let write: Write = serde_json::from_value(serde_json::Value::Object(fields))
        .map_err(|_| invalid("body", InvalidReason::BodyInvalid))?;
    if write.version < 0 {
        return Err(invalid("version", InvalidReason::VersionInvalid));
    }
    let wanted = write
        .default
        .as_deref()
        .map(|text| parse(text).ok_or(invalid("default", InvalidReason::ParameterInvalid)))
        .transpose()?;
    Ok((write, wanted))
}

fn invalid(field: &'static str, reason: InvalidReason) -> GatewayError {
    GatewayError::Invalid { field, reason }
}
