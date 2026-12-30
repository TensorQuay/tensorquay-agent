//! TK-U-069: a reply's text may take a word from the conversation's history. Each `{after:<words>}` in a text event becomes
//! what follows the last of these words, up to the next space, so a scripted agent can name a file whose name a tool chose
//! (WEB-E2E-284: a saved screen's name is its minute). Words the history doesn't hold refuse the request loudly.
use super::support::*;
use serde_json::{Value, json};
use std::{io::Write, time::Duration};
use tokio::process::Command;

fn scenario(text: &str) -> String {
    json!({"model": "fixture", "select": "prompt", "responses": [{
        "when": "Show me the form",
        "events": [{"type": "text", "text": text}],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1}
    }]})
    .to_string()
}

async fn post(
    server: &Binary,
    results: &[&str],
) -> Result<(u16, String), Box<dyn std::error::Error>> {
    let mut messages = vec![json!({"role": "user", "content": "Show me the form"})];
    messages.extend(
        results
            .iter()
            .map(|content| json!({"role": "tool", "tool_call_id": "c", "content": content})),
    );
    let body: Value = json!({"model": "fixture", "stream": true, "messages": messages});
    let response = server
        .client
        .post(format!("{}/v1/chat/completions", server.base))
        .bearer_auth(TOKEN)
        .json(&body)
        .send()
        .await?;
    Ok((response.status().as_u16(), response.text().await?))
}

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

// TEST: TK-U-069
#[tokio::test]
async fn tk_u_069_a_text_takes_the_word_after_the_last_of_the_words_it_names() -> TestResult {
    let server = Binary::start(&scenario(
        "Here it is.\n\n![The form]({after:Saved the screen as })\n\nShall I send it?",
    ))
    .await?;
    let (status, wire) = post(
        &server,
        &[
            "Saved the screen as screenshots/a.png (1280×800), a file.",
            "Saved the screen as screenshots/b.png (1280×800), a file.",
        ],
    )
    .await?;
    assert_eq!(status, 200, "{wire}");
    assert_eq!(
        text(&wire)?,
        "Here it is.\n\n![The form](screenshots/b.png)\n\nShall I send it?"
    );
    for without in [&[][..], &["Saved the screen as "][..]] {
        let (status, wire) = post(&server, without).await?;
        assert_eq!(status, 422, "{wire}");
        assert!(
            wire.contains("the conversation's history holds no"),
            "{wire}"
        );
    }
    server.stop().await?;
    Ok(())
}

// TEST: TK-U-069
#[tokio::test]
async fn tk_u_069_a_malformed_placeholder_stops_the_scenario_from_loading() -> TestResult {
    for malformed in [
        "The form {after:}.",
        "The form {after: }.",
        "The form {after:Saved as",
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
