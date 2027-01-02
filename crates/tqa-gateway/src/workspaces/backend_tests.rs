//! GW-U-242: a workspace's backend names, a workspace without one running on the configured backend, and the Desktop
//! rule (a Desktop task never runs in a microVM workspace; a new Desktop workspace is a Docker one). GW-I-468: whether
//! tasks start in microVMs here, so that their environments' root filesystems are built.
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

#[test]
fn gw_u_242_a_new_workspace_runs_where_its_tasks_can_start_now() {
    let here = |microvm_ready, docker_runs| Here {
        configured: SandboxBackend::Docker,
        docker_runs,
        microvm_ready,
    };
    let (docker, vm) = (SandboxBackend::Docker, SandboxBackend::Firecracker);
    // The choice where it can start.
    assert_eq!(place(vm, here(true, true)), vm);
    assert_eq!(place(docker, here(true, true)), docker);
    // MicroVMs not ready (or the environment without a root filesystem): Docker, where it runs.
    assert_eq!(place(vm, here(false, true)), docker);
    // Docker not running (microVMs alone): microVMs, even when not ready; nothing else could start it.
    assert_eq!(place(docker, here(true, false)), vm);
    assert_eq!(place(vm, here(false, false)), vm);
}

// GW-U-353: a new workspace goes where it was wanted while its environment's file system is being built: placed in
// Docker for those minutes, it would stay there for good.
#[test]
fn gw_u_353_a_build_under_way_counts_as_ready_and_nothing_else_does() {
    for awaited in [true, false] {
        assert!(!startable(false, Some(true), awaited), "no microVMs here");
        assert!(!startable(false, Some(false), awaited), "no microVMs here");
        assert!(startable(true, Some(true), awaited));
        assert!(startable(true, None, awaited), "can't be told: as before");
    }
    assert!(startable(true, Some(false), true), "on its way");
    assert!(!startable(true, Some(false), false), "missing or failed");
}

/// A workspace of `owner` on `backend`.
async fn workspace(
    connection: &mut PgConnection,
    owner: Uuid,
    backend: &str,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO workspaces (id, owner_id, name, backend) VALUES ($1, $2, 'w', $3)")
        .bind(id)
        .bind(owner)
        .bind(backend)
        .execute(connection)
        .await?;
    Ok(id)
}

// TEST: GW-I-468
/// The administrator went back to Docker for new workspaces, and one colleague's stays in a microVM. After an upgrade
/// nothing built its environment's root filesystem, so its tasks couldn't start (seen on the 18.5.0 candidate).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_468_a_workspace_in_a_microvm_needs_them_whatever_new_ones_get(
    pool: sqlx::PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    const DOCKER: SandboxBackend = SandboxBackend::Docker;
    let mut connection = pool.acquire().await?;
    let owner = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, email, password_hash, role) VALUES ($1, 'kim@example.invalid', 'x', 'member')",
    )
    .bind(owner)
    .execute(&mut *connection)
    .await?;
    let choose = "UPDATE sandbox_backend_settings SET default_backend = $1 WHERE id = 1";
    let state = "UPDATE workspaces SET state = $2 WHERE id = $1";

    // Controls: nothing is built for nobody. A build takes up to a minute and about a gigabyte.
    assert!(
        !microvms_used(&mut connection, DOCKER).await?,
        "nothing there"
    );
    workspace(&mut connection, owner, "docker").await?;
    assert!(
        !microvms_used(&mut connection, DOCKER).await?,
        "only Docker's"
    );

    let kims = workspace(&mut connection, owner, "firecracker").await?;
    assert!(microvms_used(&mut connection, DOCKER).await?, "Kim's");
    sqlx::query(choose)
        .bind("docker")
        .execute(&mut *connection)
        .await?;
    assert!(
        microvms_used(&mut connection, SandboxBackend::Firecracker).await?,
        "Docker chosen on the page, Kim's still there"
    );
    sqlx::query(state)
        .bind(kims)
        .bind("deleted")
        .execute(&mut *connection)
        .await?;
    assert!(
        !microvms_used(&mut connection, SandboxBackend::Firecracker).await?,
        "Kim's is deleted, and Docker is chosen over the configuration"
    );

    // As before: where new workspaces run in microVMs, with none there yet.
    sqlx::query(choose)
        .bind("firecracker")
        .execute(&mut *connection)
        .await?;
    assert!(microvms_used(&mut connection, DOCKER).await?, "chosen");
    Ok(())
}
