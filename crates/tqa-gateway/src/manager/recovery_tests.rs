//! GW-U-265: what the gateway's start makes of a sandbox record. Only a record whose sandbox is known to be gone may
//! give up its place (GW-I-478); one whose microVM engine doesn't answer is kept, whatever else it says.
use super::{Found, Record, found};
use tqa_sandbox::{BackendKind, SandboxHandle};

const TASK: &str = "0199a0f0-0000-7000-8000-000000000001";
const OTHER: &str = "0199a0f0-0000-7000-8000-000000000002";

fn handle(kind: BackendKind, id: &str, task: &str) -> Result<SandboxHandle, &'static str> {
    Ok(SandboxHandle {
        kind,
        id: id.into(),
        conversation_id: task.parse().map_err(|_| "id")?,
        created_at: std::time::SystemTime::UNIX_EPOCH,
    })
}

fn record(backend: &str, sandbox: Option<&str>, phase: &str) -> Result<Record, &'static str> {
    Ok(Record {
        conversation_id: TASK.parse().map_err(|_| "id")?,
        sandbox_id: sandbox.map(str::to_owned),
        phase: phase.into(),
        backend: backend.into(),
    })
}

// TEST: GW-U-265
#[test]
fn gw_u_265_a_record_is_gone_only_when_its_engine_says_so() -> Result<(), &'static str> {
    let running = handle(BackendKind::Docker, "sandbox-1", TASK)?;
    let live = [
        handle(BackendKind::Docker, "sandbox-2", OTHER)?,
        running.clone(),
    ];
    let away = [BackendKind::Firecracker];
    for phase in ["starting", "live", "destroying"] {
        let microvm = record("firecracker", Some("sandbox-3"), phase)?;
        assert_eq!(found(&microvm, &live, &away), Found::EngineAway, "{phase}");
    }
    let microvm = record("firecracker", Some("sandbox-3"), "live")?;
    assert_eq!(
        found(&microvm, &live, &[]),
        Found::Gone,
        "its engine answered"
    );
    for away in [&[][..], &away[..]] {
        let docker = record("docker", Some("sandbox-1"), "live")?;
        assert_eq!(
            found(&docker, &live, away),
            Found::Running(running.clone()),
            "the microVMs' engine is nothing to it"
        );
        let retiring = record("docker", Some("sandbox-1"), "destroying")?;
        assert_eq!(found(&retiring, &live, away), Found::Retiring);
        for sandbox in [None, Some("sandbox-2"), Some("sandbox-9")] {
            let gone = record("docker", sandbox, "live")?;
            assert_eq!(found(&gone, &live, away), Found::Gone, "{sandbox:?}");
        }
    }
    Ok(())
}
