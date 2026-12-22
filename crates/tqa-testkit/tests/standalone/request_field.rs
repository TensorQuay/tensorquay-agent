//! TK-U-056: a reply's text may quote the request it answers. Each `{request:<JSON pointer>}` in a text event becomes
//! the value at that pointer in the request's body (a string as it is, any other value as JSON) or `none` when the body
//! has none, so a real-stack test reads, in the agent's answer, what reached the model: the reasoning level as each
//! protocol carries it (ADR-0047, WEB-E2E-221). A malformed placeholder stops the scenario from loading.
use super::support::*;
use serde_json::{Value, json};
use std::{io::Write, time::Duration};
use tokio::process::Command;

fn scenario(text: &str) -> String {
    json!({"model": "fixture", "select": "prompt", "responses": [{
        "when": "Which level reached you",
        "events": [{"type": "text", "text": text}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1}
    }]})
    .to_string()
}

/// The answer's text, joined from a Chat stream's deltas.
fn text(wire: &str) -> Result<String, Box<dyn std::error::Error>> {
    Ok(chunks(wire)?
        .iter()
        .filter_map(|chunk| {
            chunk["choices"][0]["delta"]["content"]
                .as_str()
                .map(str::to_owned)
        })
        .collect())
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

// TEST: TK-U-056
#[tokio::test]
async fn tk_u_056_a_reply_quotes_the_request_fields_it_names() -> TestResult {
    let server = Binary::start(&scenario(
        "Chat {request:/reasoning_effort}, Responses {request:/reasoning/effort}, \
         Messages {request:/output_config/effort} with {request:/thinking/budget_tokens}, \
         nothing {request:/absent}.",
    ))
    .await?;
    let body = json!({"model": "fixture", "stream": true,
        "messages": [{"role": "user", "content": "Which level reached you?"}],
        "reasoning_effort": "high", "reasoning": {"effort": "low"},
        "output_config": {"effort": "medium"}, "thinking": {"type": "enabled", "budget_tokens": 2048}});
    let (status, wire) = post(&server, &body).await?;
    assert_eq!(status, 200, "{wire}");
    assert_eq!(
        text(&wire)?,
        "Chat high, Responses low, Messages medium with 2048, nothing none."
    );
    // The next request's own values, never the first one's.
    let mut low = body.clone();
    low["reasoning_effort"] = json!("low");
    let (status, wire) = post(&server, &low).await?;
    assert_eq!(status, 200, "{wire}");
    assert!(text(&wire)?.starts_with("Chat low,"), "{wire}");
    server.stop().await?;
    Ok(())
}

// TEST: TK-U-056
#[tokio::test]
async fn tk_u_056_a_malformed_request_placeholder_stops_the_scenario_from_loading() -> TestResult {
    for malformed in [
        "Level {request:}.",
        "Level {request:reasoning_effort}.",
        "Level {request:/reasoning_effort",
    ] {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(scenario(malformed).as_bytes())?;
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
