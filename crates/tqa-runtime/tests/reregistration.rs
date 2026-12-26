//! RT-I-086: a later registration of the same session (a redial, after the gateway started again or the link dropped)
//! reaches the next run with every field that isn't frozen. Here the two a run shows by itself: the install CA its
//! bundle file holds, and the task tools a gateway at revision 17 offers.
#[path = "support/fixture.rs"]
mod support;
use serde_json::{Value, json};
use std::time::Duration;
use support::*;
use tqa_types::ClientFrame;

/// The fixture's session with `changes`.
fn with(changes: &Value) -> Result<ClientFrame, Box<dyn std::error::Error>> {
    let mut session = serde_json::to_value(session()?)?;
    for (name, field) in changes.as_object().ok_or("an object")? {
        session[name] = field.clone();
    }
    Ok(ClientFrame::parse(&serde_json::to_vec(&session)?)?)
}

/// The link drops and the runtime dials again after its first wait (RT-I-014's way).
async fn redialled(f: &Fixture, registrations: usize) -> TestResult {
    f.gateway.disconnect();
    let delay = Duration::from_millis(125);
    wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
    f.clock.advance(delay)?;
    f.gateway.wait_for_registrations(registrations).await?;
    Ok(())
}

/// One message, to its run's end.
async fn run(f: &Fixture, runs: usize) -> TestResult {
    f.gateway.send(user()).await?;
    wait_for(|| {
        f.gateway
            .frames()
            .iter()
            .filter(|frame| {
                matches!(frame, tqa_types::ServerFrame::Event { event, .. } if event_name(event) == "run.completed")
            })
            .count()
            == runs
    })
    .await
}

// TEST: RT-I-086
/// A rotated install CA reaches the runs after the redial: the bundle file a new run writes holds the new CA, never
/// the first (found by the host-keys CA's real run on 20 Dec 2026: a new run in a carried-over sandbox kept the old).
#[tokio::test]
async fn rt_i_086_a_new_run_after_a_redial_trusts_the_ca_the_redial_brought() -> TestResult {
    let f = Fixture::new(vec![answer(), answer()]).await?;
    f.gateway.set_session(with(
        &json!({"host_ca": "-----BEGIN CERTIFICATE-----\nQ0FPTkU=\n-----END CERTIFICATE-----\n"}),
    )?)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    run(&f, 1).await?;
    let bundle = f.directory.path().join("state").join("host-ca-bundle.pem");
    assert!(
        std::fs::read_to_string(&bundle)?.contains("Q0FPTkU="),
        "the first run trusts the first CA"
    );
    f.gateway.set_session(with(
        &json!({"host_ca": "-----BEGIN CERTIFICATE-----\nQ0FUV08=\n-----END CERTIFICATE-----\n"}),
    )?)?;
    redialled(&f, 2).await?;
    run(&f, 2).await?;
    let written = std::fs::read_to_string(&bundle)?;
    assert!(
        written.contains("Q0FUV08="),
        "the run after the redial trusts the CA the redial brought"
    );
    assert!(!written.contains("Q0FPTkU="), "and not the first one");
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-086
/// A gateway upgraded while the sandbox kept running: once the redial says revision 17, the next run is offered the
/// task tools that revision brings.
#[tokio::test]
async fn rt_i_086_a_new_run_after_a_redial_has_what_the_gateways_new_revision_brings() -> TestResult
{
    let f = Fixture::new(vec![answer(), answer()]).await?;
    f.gateway
        .set_session(with(&json!({"gateway_revision": 16}))?)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    run(&f, 1).await?;
    f.gateway
        .set_session(with(&json!({"gateway_revision": 17}))?)?;
    redialled(&f, 2).await?;
    run(&f, 2).await?;
    let offered: Vec<Vec<String>> = f
        .gateway
        .model_requests()
        .into_iter()
        .map(|request| {
            request.body["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
                .collect()
        })
        .collect();
    assert_eq!(offered.len(), 2, "one model request a run");
    assert!(
        !offered[0].iter().any(|name| name == "send_to_task"),
        "revision 16: no task tools"
    );
    assert!(
        offered[1].iter().any(|name| name == "send_to_task"),
        "revision 17 after the redial: {:?}",
        offered[1]
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

/// The processes whose environment names `mark`: a server started with it.
#[cfg(target_os = "linux")]
fn marked(mark: &str) -> usize {
    std::fs::read_dir("/proc").map_or(0, |entries| {
        entries
            .flatten()
            .filter_map(|entry| std::fs::read(entry.path().join("environ")).ok())
            .filter(|environment| {
                environment
                    .split(|byte| *byte == 0)
                    .any(|variable| variable == mark.as_bytes())
            })
            .count()
    })
}

// TEST: RT-I-086
/// A tool server taken from the task while its sandbox runs, and another one added (GW-I-483): after the redial the next
/// run is offered the new one's tools alone, and the process of the one taken away has ended.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn rt_i_086_a_server_taken_away_ends_with_the_redial_and_a_new_one_starts() -> TestResult {
    let f = Fixture::in_memory(vec![answer(), answer()]).await?;
    let mark = f.directory.path().display().to_string();
    let server = |name: &str| {
        json!({"name": name, "transport": {"kind": "stdio", "command": env!("CARGO_BIN_EXE_tqa-fake-mcp"),
            "env": {"SERVER_OF_THIS_TEST": format!("{mark}/{name}")}}})
    };
    let running = |name: &str| marked(&format!("SERVER_OF_THIS_TEST={mark}/{name}"));
    f.gateway
        .set_session(with(&json!({"mcp": [server("books")]}))?)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    run(&f, 1).await?;
    assert_eq!((running("books"), running("maps")), (1, 0), "before");
    f.gateway
        .set_session(with(&json!({"mcp": [server("maps")]}))?)?;
    redialled(&f, 2).await?;
    run(&f, 2).await?;
    let offered: Vec<Vec<String>> = f
        .gateway
        .model_requests()
        .into_iter()
        .map(|request| {
            request.body["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
                .filter(|name| name.starts_with("mcp__"))
                .collect()
        })
        .collect();
    assert_eq!(offered.len(), 2, "one model request a run");
    assert!(
        offered[0]
            .iter()
            .all(|name| name.starts_with("mcp__books__"))
            && !offered[0].is_empty()
    );
    assert!(
        offered[1]
            .iter()
            .all(|name| name.starts_with("mcp__maps__"))
            && !offered[1].is_empty(),
        "after the redial: {:?}",
        offered[1]
    );
    assert_eq!((running("books"), running("maps")), (0, 1), "after");
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}
