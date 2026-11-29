//! GW-U-242: a workspace's backend names, a workspace without one running on the configured backend, and the Desktop
//! rule (a Desktop task never runs in a microVM workspace; a new Desktop workspace is a Docker one).
use super::*;

#[test]
fn gw_u_242_names_round_trip_and_unknown_text_is_refused() {
    for backend in [SandboxBackend::Docker, SandboxBackend::Firecracker] {
        assert_eq!(parse(name(backend)), Some(backend));
    }
    assert_eq!(parse("Docker"), None);
    assert_eq!(parse(""), None);
    assert_eq!(parse("kata"), None);
}

#[test]
fn gw_u_242_a_workspace_without_a_backend_runs_on_the_configured_one() -> Result<(), GatewayError> {
    assert_eq!(
        stored(None, SandboxBackend::Firecracker)?,
        SandboxBackend::Firecracker
    );
    assert_eq!(
        stored(None, SandboxBackend::Docker)?,
        SandboxBackend::Docker
    );
    assert_eq!(
        stored(Some("docker"), SandboxBackend::Firecracker)?,
        SandboxBackend::Docker
    );
    assert!(matches!(
        stored(Some("vm"), SandboxBackend::Docker),
        Err(GatewayError::Configuration(_))
    ));
    Ok(())
}

#[test]
fn gw_u_242_a_desktop_task_needs_a_docker_workspace() {
    assert!(admits_desktop(SandboxBackend::Docker, true).is_ok());
    assert!(admits_desktop(SandboxBackend::Firecracker, false).is_ok());
    assert!(matches!(
        admits_desktop(SandboxBackend::Firecracker, true),
        Err(GatewayError::Conflict("desktop_needs_docker"))
    ));
}

#[test]
fn gw_u_242_a_new_desktop_workspace_is_docker_where_docker_runs_and_refused_elsewhere() {
    assert_eq!(desktop_backend(true).ok(), Some(SandboxBackend::Docker));
    assert!(matches!(
        desktop_backend(false),
        Err(GatewayError::Conflict("desktop_needs_docker"))
    ));
}
