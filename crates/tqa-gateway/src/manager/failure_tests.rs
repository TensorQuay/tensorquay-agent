//! GW-U-028: a refused sandbox specification is logged with its field and bounded reason, and a failed preflight with
//! its fixed reason at ERROR, so an operator can see which setting to change; the API error stays the flat cause, and
//! backend details are never logged.
use super::failure;
use crate::GatewayError;
use std::{
    io,
    sync::{Arc, Mutex},
};
use tqa_sandbox::SandboxError;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);
impl io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut buffer = self
            .0
            .lock()
            .map_err(|_| io::Error::other("capture lock"))?;
        buffer.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn logged(error: SandboxError) -> Result<(GatewayError, String), Box<dyn std::error::Error>> {
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let mapped = tracing::subscriber::with_default(subscriber, || failure("create")(error));
    let text = String::from_utf8(capture.0.lock().map_err(|_| "capture lock")?.clone())?;
    Ok((mapped, text))
}

#[test]
fn gw_u_028_a_refused_specification_is_logged_by_field_and_reason()
-> Result<(), Box<dyn std::error::Error>> {
    let reason = "the image declares environment keys the specification does not set: HOME, PATH";
    let (mapped, text) = logged(SandboxError::InvalidSpec {
        field: "image",
        reason: reason.into(),
    })?;
    assert!(matches!(
        mapped,
        GatewayError::Sandbox {
            stage: "create",
            cause: "invalid sandbox specification"
        }
    ));
    for expected in ["create", "image", reason] {
        assert!(text.contains(expected), "{text}");
    }
    let (_, text) = logged(SandboxError::Backend("private engine detail".into()))?;
    assert!(!text.contains("private engine detail"), "{text}");
    Ok(())
}

#[test]
fn gw_u_028_a_failed_preflight_is_logged_at_error_with_its_reason()
-> Result<(), Box<dyn std::error::Error>> {
    let reason = "per-sandbox networks need [sandbox] gateway_container";
    let (mapped, text) = logged(SandboxError::Preflight(reason))?;
    assert!(matches!(
        mapped,
        GatewayError::Sandbox {
            stage: "create",
            cause: "backend preflight failed"
        }
    ));
    for expected in ["ERROR", "create", reason] {
        assert!(text.contains(expected), "{text}");
    }
    Ok(())
}

// TEST: GW-U-086
#[test]
fn gw_u_086_an_environment_that_failed_before_the_runtime_is_a_sandbox_failure()
-> Result<(), Box<dyn std::error::Error>> {
    // Exit 126: the microVM's guest init failed (a workspace disk that won't mount), or Docker couldn't run the
    // image's entrypoint. The agent never started, so it's the environment's failure, and the log keeps the code.
    let (mapped, text) = logged(SandboxError::RuntimeExited {
        code: tqa_sandbox::ENVIRONMENT_FAILED_EXIT,
    })?;
    assert!(
        matches!(
            mapped,
            GatewayError::Sandbox {
                stage: "create",
                cause: "environment failed before the runtime started"
            }
        ),
        "{mapped:?}"
    );
    assert_eq!(mapped.code(), "sandbox_failed");
    assert!(text.contains("126"), "{text}");
    // The runtime's own exits (0 to 4; 5 is GW-U-327's) are still the agent stopping while it started.
    for code in [0, 1, 2, 3, 4, -1] {
        let (mapped, _) = logged(SandboxError::RuntimeExited { code })?;
        assert!(
            matches!(mapped, GatewayError::RuntimeExited { code: exited } if exited == code),
            "{mapped:?}"
        );
    }
    Ok(())
}

// TEST: GW-I-208
#[test]
fn gw_i_208_only_a_failed_create_is_retried() {
    use super::recovery::create_failed;
    // A create the backend couldn't make: a full disk, an engine past its bound.
    assert!(create_failed(&failure("create")(SandboxError::Backend(
        "disk full".into()
    ))));
    assert!(create_failed(&failure("create")(SandboxError::Timeout)));
    // A runtime that dies at start (candidate 14a), a start that failed, a deleted task, a store failure: not a create's.
    assert!(!create_failed(&failure("start")(
        SandboxError::RuntimeExited { code: 2 }
    )));
    assert!(!create_failed(&failure("create")(
        SandboxError::RuntimeExited { code: 2 }
    )));
    assert!(!create_failed(&failure("start")(SandboxError::Timeout)));
    assert!(!create_failed(&GatewayError::Conflict(
        "conversation_deleted"
    )));
    assert!(!create_failed(&GatewayError::StoreUnavailable));
}

// TEST: GW-U-327
/// Only an end that can be told apart has a reason; everything else keeps the general words.
/// Exit 126 says nothing of a sandbox that ended; of an action that failed at its start it says that the environment itself
/// failed (GW-U-326).
#[test]
fn gw_u_327_why_a_sandbox_ended_is_named_only_where_it_is_known() {
    use super::start_cause;
    use super::worker::{failure_code, known_end};
    use tqa_types::{ErrorCode, StartCause};
    for (code, memory, known, at_start) in [
        (
            137,
            true,
            Some(StartCause::Memory),
            ErrorCode::RuntimeStartFailed,
        ),
        (
            5,
            false,
            Some(StartCause::History),
            ErrorCode::RuntimeStartFailed,
        ),
        // Killed, and the engine doesn't say why (GW-I-690).
        (
            137,
            false,
            Some(StartCause::Killed),
            ErrorCode::RuntimeStartFailed,
        ),
        (1, true, None, ErrorCode::RuntimeStartFailed),
        (0, false, None, ErrorCode::RuntimeStartFailed),
        (126, false, None, ErrorCode::SandboxFailed),
    ] {
        let ended = SandboxError::ended(code, memory);
        assert_eq!(known_end(&ended), known, "{code}, {memory}");
        let failed = failure("start")(ended);
        // An action that failed says more: 126 is the environment's own fault (GW-U-326).
        let why = known.or((code == 126).then_some(StartCause::Environment));
        assert_eq!(start_cause(&failed), why, "{code}, {memory}");
        // The code stays one that every page knows.
        assert_eq!(failure_code(&failed), at_start, "{code}, {memory}");
        assert_eq!(failed.code(), at_start.as_str(), "{code}, {memory}");
    }
}

// TEST: GW-U-326
/// Every way an engine can fail has its word for the page, or none on purpose; the engine's own text is in no frame. A new
/// way doesn't compile here until somebody has decided.
#[test]
fn gw_u_326_each_failed_start_has_its_word_and_never_the_engines_text()
-> Result<(), Box<dyn std::error::Error>> {
    fn expected(error: &SandboxError) -> Option<&'static str> {
        match error {
            SandboxError::Backend(_) => Some("engine"),
            error if error.lacks_rootfs() => Some("image"),
            SandboxError::Preflight(_) => Some("host"),
            SandboxError::ImageNotFound | SandboxError::ImageDigestMismatch => Some("image"),
            SandboxError::InvalidSpec { .. } => Some("setting"),
            SandboxError::Timeout => Some("slow"),
            SandboxError::OffNetwork => Some("network"),
            SandboxError::OutOfMemory => Some("memory"),
            SandboxError::RuntimeExited { code } => match *code {
                // Of an action that failed; a running sandbox's own end with it has no word (GW-U-327).
                tqa_sandbox::ENVIRONMENT_FAILED_EXIT => Some("environment"),
                tqa_sandbox::HISTORY_FULL_EXIT => Some("history"),
                tqa_sandbox::KILLED_EXIT => Some("killed"),
                2 => Some("agent_settings"),
                3 => Some("no_answer"),
                _ => None,
            },
            SandboxError::RuntimeTooOld { .. } => Some("too_old"),
            // They say nothing a person could act on, or are tried again.
            SandboxError::HostDied
            | SandboxError::NotFound
            | SandboxError::Cancelled
            | SandboxError::Capacity => None,
        }
    }
    let secret = "/srv/private/volume-of-ana sk-proj-plum47garden";
    let mut errors = vec![
        SandboxError::Backend(secret.into()),
        SandboxError::Preflight("the kernel lacks a feature"),
        SandboxError::Preflight("no rootfs was built for this image"),
        SandboxError::ImageNotFound,
        SandboxError::ImageDigestMismatch,
        SandboxError::InvalidSpec {
            field: "memory",
            reason: secret.into(),
        },
        SandboxError::Timeout,
        SandboxError::OffNetwork,
        SandboxError::OutOfMemory,
        SandboxError::RuntimeTooOld { needs: 10, has: 9 },
        SandboxError::HostDied,
        SandboxError::NotFound,
        SandboxError::Cancelled,
        SandboxError::Capacity,
    ];
    errors
        .extend([-1, 0, 1, 2, 3, 4, 5, 126, 137].map(|code| SandboxError::RuntimeExited { code }));
    assert_eq!(
        errors.iter().filter(|error| error.lacks_rootfs()).count(),
        1
    );
    for error in errors {
        let (word, name) = (expected(&error), error.to_string());
        let frame = serde_json::to_value(failure("create")(error).frame())?;
        assert_eq!(
            frame.get("cause").and_then(serde_json::Value::as_str),
            word,
            "{name}"
        );
        let text = frame.to_string();
        assert!(
            !text.contains("private") && !text.contains("plum47"),
            "{text}"
        );
    }
    Ok(())
}
