use crate::SandboxError;
use std::{future::Future, time::Duration};
use tokio_util::sync::CancellationToken;

pub(super) fn missing(error: &bollard::errors::Error) -> bool {
    matches!(
        error,
        bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        }
    )
}

/// Whether the daemon refused a request because the name is taken (409).
pub(super) fn conflict(error: &bollard::errors::Error) -> bool {
    matches!(
        error,
        bollard::errors::Error::DockerResponseServerError {
            status_code: 409,
            ..
        }
    )
}

pub(super) fn map_error(error: &bollard::errors::Error) -> SandboxError {
    if missing(error) {
        SandboxError::NotFound
    } else {
        SandboxError::Backend("Docker API request failed".into())
    }
}

/// Why the engine can't be reached at all, named for the operator, or `None` (SBX-U-029). Without it a gateway whose
/// container lacks the socket's group logged only "backend operation failed" (18.3.0's final-build walk, 30 Nov 2026).
/// The texts are fixed and name no path; the walk goes through each error's sources, where bollard wraps the
/// connector's I/O error.
pub(crate) fn engine_unreachable(error: &bollard::errors::Error) -> Option<SandboxError> {
    use std::io::ErrorKind;
    const MISSING: &str = "the Docker socket was not found: mount the engine's socket (TQA_DOCKER_SOCKET) or set DOCKER_HOST";
    if matches!(error, bollard::errors::Error::SocketNotFoundError(_)) {
        return Some(SandboxError::Preflight(MISSING));
    }
    // An IOError is `#[error(transparent)]`: its source() skips the I/O error itself, so it is read first.
    let first: &(dyn std::error::Error + 'static) = match error {
        bollard::errors::Error::IOError { err } => err,
        other => other,
    };
    let mut current = Some(first);
    while let Some(layer) = current {
        if let Some(io) = layer.downcast_ref::<std::io::Error>() {
            return match io.kind() {
                ErrorKind::PermissionDenied => Some(SandboxError::Preflight(
                    "the Docker socket refused this process (permission denied): it needs the socket's group \
                     (TQA_DOCKER_GID)",
                )),
                ErrorKind::ConnectionRefused => Some(SandboxError::Preflight(
                    "nothing answers on the Docker socket: start the Docker Engine",
                )),
                ErrorKind::NotFound => Some(SandboxError::Preflight(MISSING)),
                _ => None,
            };
        }
        current = layer.source();
    }
    None
}

/// The first request to the engine: as [`request`], with an unreachable engine's cause named.
pub(super) async fn reach<T>(
    bound: Duration,
    future: impl Future<Output = Result<T, bollard::errors::Error>>,
) -> Result<T, SandboxError> {
    tokio::time::timeout(bound, future)
        .await
        .map_err(|_| SandboxError::Timeout)?
        .map_err(|error| engine_unreachable(&error).unwrap_or_else(|| map_error(&error)))
}

pub(super) async fn request<T>(
    bound: Duration,
    future: impl Future<Output = Result<T, bollard::errors::Error>>,
) -> Result<T, SandboxError> {
    tokio::time::timeout(bound, future)
        .await
        .map_err(|_| SandboxError::Timeout)?
        .map_err(|error| map_error(&error))
}

pub(super) async fn cancellable<T>(
    cancel: &CancellationToken,
    future: impl Future<Output = Result<T, SandboxError>>,
) -> Result<T, SandboxError> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(SandboxError::Cancelled),
        result = future => result,
    }
}

pub(super) fn check_cancel(cancel: &CancellationToken) -> Result<(), SandboxError> {
    if cancel.is_cancelled() {
        Err(SandboxError::Cancelled)
    } else {
        Ok(())
    }
}
