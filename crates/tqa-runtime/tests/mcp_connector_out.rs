//! A connector the agent can't use is said, with its reason, and tried again (GW-I-484; found in a joint test on 22 Dec
//! 2026: without its key an agent guessed two hundred calls at the service's address, or kept books of its own in a file;
//! and a key added later, or a server that was back, never counted in that task).
#[path = "support/mcp_proxy.rs"]
mod support;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::json;
use support::*;
use tqa_runtime::{SupervisedGroups, testing::McpSupervisor};
use tqa_tools::ToolRegistry;
use tqa_types::{Event, McpServer, McpServerState};

fn connectors(names: &[&str]) -> Result<Vec<McpServer>, serde_json::Error> {
    serde_json::from_value(
        names
            .iter()
            .map(|name| json!({"name": name, "transport": {"kind": "gateway", "connector": name}}))
            .collect(),
    )
}

/// What a run's start reports: each event's connector, state and reason.
fn told(events: &[Event]) -> Vec<(&str, McpServerState, Option<&str>)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::McpServer {
                name,
                state,
                reason,
                ..
            } => Some((name.as_str(), *state, reason.as_deref())),
            _ => None,
        })
        .collect()
}

fn supervisor(origin: url::Url, handshake: Duration) -> McpSupervisor {
    McpSupervisor::new(
        SupervisedGroups::default(),
        handshake,
        Some((origin, token())),
    )
}

/// Answers as a connector whose remote works, with one tool.
fn works(seen: &Seen) -> Answer {
    let result = match seen.body["method"].as_str() {
        Some("initialize") => json!({"protocolVersion": "2025-06-18"}),
        Some("tools/list") => {
            json!({"tools": [{"name": "actor_me", "inputSchema": {"type": "object"}}]})
        }
        _ => return json_answer(202, &json!(null)),
    };
    json_answer(
        200,
        &json!({"jsonrpc": "2.0", "id": seen.body["id"], "result": result}),
    )
}

// TEST: RT-I-091
#[tokio::test]
async fn rt_i_091_the_reason_a_connector_is_out_is_the_gateways_own() -> TestResult {
    for (status, code) in [
        (424, "connector_credential_missing"),
        (424, "connector_credential_rejected"),
        (424, "secret_unavailable"),
        (502, "connector_unavailable"),
        (504, "connector_timeout"),
        (404, "not_found"),
    ] {
        let (origin, _) = proxy(Arc::new(move |_, _| refusal(status, code))).await?;
        let mut supervisor = supervisor(origin, HANDSHAKE);
        supervisor.configure(&connectors(&["ledger"])?).await;
        let workspace = tempfile::tempdir()?;
        let events = supervisor
            .prepare_run(&mut ToolRegistry::new(), workspace.path())
            .await;
        let out = [("ledger", McpServerState::Disabled, Some(code))];
        assert_eq!(told(&events), out);
        assert_eq!(supervisor.out(), [("ledger", code)]);
    }
    // Nothing at the gateway's address, and one that takes the request and never answers.
    let nothing = url::Url::parse("http://127.0.0.1:9")?;
    let (hangs, _) = proxy(Arc::new(|_, _| Answer {
        delay: Duration::from_secs(30),
        ..json_answer(200, &json!({}))
    }))
    .await?;
    for (origin, code) in [
        (nothing, "connector_unavailable"),
        (hangs, "connector_timeout"),
    ] {
        let mut supervisor = supervisor(origin, Duration::from_millis(500));
        supervisor.configure(&connectors(&["ledger"])?).await;
        let workspace = tempfile::tempdir()?;
        supervisor
            .prepare_run(&mut ToolRegistry::new(), workspace.path())
            .await;
        assert_eq!(supervisor.out(), [("ledger", code)]);
    }
    Ok(())
}

// TEST: RT-I-092
#[tokio::test]
async fn rt_i_092_a_connector_that_was_out_is_tried_again_at_the_next_run() -> TestResult {
    // 0: no key; 1: the remote is down; 2: works.
    let now = Arc::new(AtomicU8::new(0));
    let state = now.clone();
    let (origin, _) = proxy(Arc::new(move |seen, _| {
        match state.load(Ordering::SeqCst) {
            0 => refusal(424, "connector_credential_missing"),
            1 => refusal(502, "connector_unavailable"),
            _ => works(seen),
        }
    }))
    .await?;
    let mut supervisor = supervisor(origin, HANDSHAKE);
    let list = connectors(&["ledger"])?;
    let workspace = tempfile::tempdir()?;
    let mut run = async |expected: &[(&str, McpServerState, Option<&str>)], tools: bool| {
        supervisor.configure(&list).await;
        let mut registry = ToolRegistry::new();
        let events = supervisor
            .prepare_run(&mut registry, workspace.path())
            .await;
        assert_eq!(told(&events), expected);
        assert_eq!(registry.get("mcp.ledger.actor_me").is_some(), tools);
        assert_eq!(supervisor.out().is_empty(), tools);
    };
    let missing = Some("connector_credential_missing");
    run(&[("ledger", McpServerState::Disabled, missing)], false).await;
    // Still out for the same reason: known, so not written again.
    run(&[], false).await;
    now.store(1, Ordering::SeqCst);
    let down = Some("connector_unavailable");
    run(&[("ledger", McpServerState::Disabled, down)], false).await;
    now.store(2, Ordering::SeqCst);
    run(&[("ledger", McpServerState::Ready, None)], true).await;
    run(&[], true).await;
    Ok(())
}

// TEST: RT-I-093
#[tokio::test]
async fn rt_i_093_connectors_that_hang_cost_a_run_one_limit_and_hide_no_other() -> TestResult {
    let limit = Duration::from_secs(1);
    let (origin, _) = proxy(Arc::new(|seen: &Seen, _| Answer {
        delay: if seen.path == "/mcp/works" {
            Duration::ZERO
        } else {
            Duration::from_secs(30)
        },
        ..works(seen)
    }))
    .await?;
    let mut supervisor = supervisor(origin, limit);
    supervisor
        .configure(&connectors(&["a", "b", "works", "c", "d"])?)
        .await;
    let workspace = tempfile::tempdir()?;
    let mut registry = ToolRegistry::new();
    let started = Instant::now();
    let events = supervisor
        .prepare_run(&mut registry, workspace.path())
        .await;
    assert!(started.elapsed() < limit * 2, "{:?}", started.elapsed());
    let out = |name| (name, McpServerState::Disabled, Some("connector_timeout"));
    assert_eq!(
        told(&events),
        [
            out("a"),
            out("b"),
            ("works", McpServerState::Ready, None),
            out("c"),
            out("d")
        ],
        "in the session's order"
    );
    assert!(registry.get("mcp.works.actor_me").is_some());
    Ok(())
}
