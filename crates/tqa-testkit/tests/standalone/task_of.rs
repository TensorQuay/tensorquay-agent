//! TK-U-055: a tool argument `{"task_of": "<title>"}` is filled per request with the id the request's history gives
//! that title in a `list_tasks` result's line (`- <id>: "<title>" (<environment>), …`, ADR-0042), the latest such line
//! when there are several, so a scripted task can message another task whose id only the run knows. A history that
//! names no task with that title is refused loudly, naming the placeholder; a malformed placeholder stops the scenario
//! from loading.
use super::support::*;
use serde_json::{Value, json};
use std::{io::Write, time::Duration};
use tokio::process::Command;

fn scenario(arguments: &Value) -> String {
    json!({"model": "fixture", "select": "prompt", "responses": [{
        "when": "Ask the sales task",
        "events": [{"type": "tool_call", "name": "send_to_task", "arguments": arguments, "split_into": 3}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1}
    }]})
    .to_string()
}

/// A Chat request whose history holds `listed`, a `list_tasks` result.
fn asking(listed: &str) -> Value {
    json!({"model": "fixture", "stream": true,
        "messages": [{"role": "user", "content": "Ask the sales task for a quote."}, {"role": "tool", "content": listed}],
        "tools": [{"type": "function", "function": {"name": "send_to_task", "parameters": {"type": "object"}}}]})
}

async fn post(server: &Binary, body: &Value) -> Result<(u16, String), Box<dyn std::error::Error>> {
    let response = server
        .client
        .post(format!("{}/v1/chat/completions", server.base))
        .bearer_auth(TOKEN)
        .json(body)
        .send()
        .await?;
    Ok((response.status().as_u16(), response.text().await?))
}

/// The tool call's arguments, joined from its fragments.
fn arguments(wire: &str) -> Result<Value, Box<dyn std::error::Error>> {
    let joined: String = chunks(wire)?
        .iter()
        .flat_map(|chunk| {
            chunk["choices"][0]["delta"]["tool_calls"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|delta| delta["function"]["arguments"].as_str().map(str::to_owned))
        .collect();
    Ok(serde_json::from_str(&joined)?)
}

const SALES: &str = "01a26b2d-4fe0-7162-8f30-b7cb7b0694c4";
const LATER: &str = "01a26b2d-5555-7162-8f30-b7cb7b0694c4";

// TEST: TK-U-055
#[tokio::test]
async fn tk_u_055_task_of_takes_the_id_the_latest_list_gives_that_title() -> TestResult {
    let placeholder = json!({"task_id": {"task_of": "Sales quotes"}, "text": "A quote, please.", "attachments": ["a.txt"]});
    let server = Binary::start(&scenario(&placeholder)).await?;
    // Two lists: the later one's id wins; a title that only starts the same, and this task itself, are other tasks.
    let listed = format!(
        "- 01a26b2d-1111-7162-8f30-b7cb7b0694c4: \"Shop chat\" (desktop), running, last active 2026-12-13T01:00:00Z (this task)\n\
         - {SALES}: \"Sales quotes\" (minimal), idle, last active 2026-12-12T23:00:00Z\n\
         - 01a26b2d-2222-7162-8f30-b7cb7b0694c4: \"Sales quotes 2025\" (minimal), idle, last active 2026-01-02T00:00:00Z\n\
         later:\n- {LATER}: \"Sales quotes\" (workstation), idle, last active 2026-12-13T01:05:00Z"
    );
    let (status, wire) = post(&server, &asking(&listed)).await?;
    assert_eq!(status, 200, "{wire}");
    assert_eq!(
        arguments(&wire)?,
        json!({"task_id": LATER, "text": "A quote, please.", "attachments": ["a.txt"]})
    );
    server.stop().await?;
    Ok(())
}

// TEST: TK-U-055
#[tokio::test]
async fn tk_u_055_a_history_without_that_title_is_refused_loudly_never_guessed() -> TestResult {
    let placeholder = json!({"task_id": {"task_of": "Sales quotes"}, "text": "Hi"});
    let server = Binary::start(&scenario(&placeholder)).await?;
    let listed = format!(
        "- {SALES}: \"Sales quotes 2025\" (minimal), idle, last active 2026-01-02T00:00:00Z"
    );
    let (status, body) = post(&server, &asking(&listed)).await?;
    assert_eq!(status, 422, "{body}");
    let error: Value = serde_json::from_str(&body)?;
    assert_eq!(
        error["error"]["message"],
        "task_of: the conversation's history lists no task titled \"Sales quotes\""
    );
    server.stop().await?;
    Ok(())
}

// TEST: TK-U-055
#[tokio::test]
async fn tk_u_055_a_malformed_placeholder_stops_the_scenario_from_loading() -> TestResult {
    for malformed in [
        json!({"task_id": {"task_of": ""}}),
        json!({"task_id": {"task_of": 7}}),
        json!({"task_id": {"task_of": "Sales", "extra": 1}}),
    ] {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(scenario(&malformed).as_bytes())?;
        let result = tokio::time::timeout(
            tqa_testkit::deadline::scaled(Duration::from_secs(5)),
            Command::new(env!("CARGO_BIN_EXE_tqa-fake-model"))
                .arg("--scenario")
                .arg(file.path())
                .kill_on_drop(true)
                .output(),
        )
        .await??;
        assert!(!result.status.success(), "accepted: {malformed}");
    }
    Ok(())
}
