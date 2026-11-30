use super::io;
use crate::SandboxError;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[tokio::test(start_paused = true)]
async fn sbx_c_010_transport_errors_and_timeouts_are_bounded_and_redacted() {
    let missing = bollard::errors::Error::DockerResponseServerError {
        status_code: 404,
        message: "synthetic-sensitive-data".into(),
    };
    assert_eq!(
        io::request(Duration::from_secs(1), async { Err::<(), _>(missing) }).await,
        Err(SandboxError::NotFound)
    );
    let failure = bollard::errors::Error::DockerResponseServerError {
        status_code: 500,
        message: "synthetic-sensitive-data".into(),
    };
    let error = io::map_error(&failure);
    assert!(error.retryable());
    assert!(!format!("{error:?} {error}").contains("synthetic-sensitive-data"));
    assert_eq!(
        io::request(
            Duration::from_secs(1),
            std::future::pending::<Result<(), bollard::errors::Error>>()
        )
        .await,
        Err(SandboxError::Timeout)
    );
    assert_eq!(
        io::request(Duration::from_secs(1), async {
            Ok::<_, bollard::errors::Error>(123)
        })
        .await,
        Ok(123)
    );
}

#[tokio::test(start_paused = true)]
async fn sbx_c_001_cancellation_precedes_success_and_interrupts_a_pending_read() {
    let cancel = CancellationToken::new();
    assert_eq!(io::check_cancel(&cancel), Ok(()));
    assert_eq!(io::cancellable(&cancel, async { Ok(123) }).await, Ok(123));
    cancel.cancel();
    assert_eq!(io::check_cancel(&cancel), Err(SandboxError::Cancelled));
    assert_eq!(
        io::cancellable(&cancel, std::future::pending::<Result<(), SandboxError>>()).await,
        Err(SandboxError::Cancelled)
    );
}

/// SBX-U-029: an engine that can't be reached at all is named for the operator: its socket missing, refused to this
/// process, or with nothing behind it, read through bollard's own wrapping of the connector's error. Any other error
/// stays the redacted transport error.
#[tokio::test]
async fn sbx_u_029_an_engine_that_cant_be_reached_says_why()
-> Result<(), Box<dyn std::error::Error>> {
    use bollard::{API_DEFAULT_VERSION, Docker};
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};
    // What the operator reads: a named cause is a preflight's fixed text; anything else would say no cause.
    let said = |result: Result<Docker, SandboxError>| match result {
        Err(SandboxError::Preflight(reason)) => reason.to_owned(),
        Err(other) => format!("unnamed: {other}"),
        Ok(_) => "reached an engine that isn't there".to_owned(),
    };
    let scratch = tempfile::tempdir()?;
    let bound = Duration::from_secs(5);

    let missing = scratch.path().join("missing.sock");
    let error = Docker::connect_with_unix(&missing.to_string_lossy(), 5, API_DEFAULT_VERSION)
        .err()
        .ok_or("a missing socket connected")?;
    let reason = said(Err(io::engine_unreachable(&error).ok_or("no cause named")?));
    assert!(reason.contains("was not found"), "{reason}");

    let closed = scratch.path().join("closed.sock");
    drop(UnixListener::bind(&closed)?);
    let docker = Docker::connect_with_unix(&closed.to_string_lossy(), 5, API_DEFAULT_VERSION)?;
    let reason = said(io::reach(bound, docker.negotiate_version()).await);
    assert!(reason.contains("nothing answers"), "{reason}");

    let denied = scratch.path().join("denied.sock");
    let _listener = UnixListener::bind(&denied)?;
    std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o000))?;
    // Root opens any socket: the refusal can only be seen as another user, as the gateway's uid 1000 is.
    if std::os::unix::net::UnixStream::connect(&denied).is_err() {
        let docker = Docker::connect_with_unix(&denied.to_string_lossy(), 5, API_DEFAULT_VERSION)?;
        let reason = said(io::reach(bound, docker.negotiate_version()).await);
        assert!(reason.contains("permission denied"), "{reason}");
    }

    let direct = bollard::errors::Error::IOError {
        err: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    };
    let reason = said(Err(io::engine_unreachable(&direct).ok_or("no cause named")?));
    assert!(reason.contains("TQA_DOCKER_GID"), "{reason}");
    for other in [
        bollard::errors::Error::DockerResponseServerError {
            status_code: 500,
            message: "synthetic-sensitive-data".into(),
        },
        bollard::errors::Error::IOError {
            err: std::io::Error::other("synthetic-sensitive-data"),
        },
    ] {
        assert_eq!(io::engine_unreachable(&other), None);
    }
    Ok(())
}
