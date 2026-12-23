//! TK-U-059: with `"names_tasks": true` in the scenario, the gateway's naming call gets the task's own first words; any
//! other request, and every scenario without the switch, gets the script as before.
use super::support::*;
use serde_json::{Value, json};

const NAMING: &str =
    "Name this task in 3 to 6 words, in its own language. Reply with the name only.";
const ASKED: &str = "Write a short Python script that lists the weekdays";

fn scenario(switch: &Value) -> String {
    let mut document = json!({"model": "fixture", "responses": [
        {"events": [{"type": "text", "text": "Scripted."}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}
    ]});
    if !switch.is_null() {
        document["names_tasks"] = switch.clone();
    }
    document.to_string()
}

/// The streamed text of a Chat request with this system message, user message and tools.
async fn answer(
    server: &Binary,
    system: &str,
    user: &str,
    tools: Value,
) -> Result<String, Box<dyn std::error::Error>> {
    let body = json!({"model": "fixture", "stream": true, "tools": tools, "messages": [
        {"role": "system", "content": system}, {"role": "user", "content": user}]});
    let sent = server
        .client
        .post(format!("{}/v1/chat/completions", server.base))
        .bearer_auth(TOKEN)
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    Ok(sent
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.strip_prefix("data: ")?).ok())
        .filter_map(|chunk| {
            chunk["choices"][0]["delta"]["content"]
                .as_str()
                .map(str::to_owned)
        })
        .collect())
}

#[tokio::test]
async fn tk_u_059_the_switch_names_a_task_by_its_first_words() -> TestResult {
    let server = Binary::start(&scenario(&json!(true))).await?;
    assert_eq!(
        answer(&server, NAMING, ASKED, json!([])).await?,
        "Write a short Python script that…"
    );
    // A task's own turn, whatever it says, keeps the script.
    let tool = json!([{"type": "function", "function": {"name": "shell", "parameters": {"type": "object"}}}]);
    assert_eq!(answer(&server, NAMING, ASKED, tool).await?, "Scripted.");
    assert_eq!(
        answer(&server, "You are an agent.", NAMING, json!([])).await?,
        "Scripted."
    );
    Ok(())
}

#[tokio::test]
async fn tk_u_059_every_other_scenario_keeps_its_script() -> TestResult {
    for switch in [Value::Null, json!(false)] {
        let server = Binary::start(&scenario(&switch)).await?;
        assert_eq!(
            answer(&server, NAMING, ASKED, json!([])).await?,
            "Scripted.",
            "{switch}"
        );
    }
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for folder in ["scenarios", "../../deploy/tests/fixtures"] {
        for entry in std::fs::read_dir(here.join(folder))? {
            files.push(entry?.path());
        }
    }
    files.retain(|path| path.extension().is_some_and(|kind| kind == "json"));
    assert!(files.len() > 5, "the scenario files moved: {files:?}");
    files.retain(|path| {
        std::fs::read_to_string(path).is_ok_and(|text| text.contains("\"names_tasks\""))
    });
    let named: Vec<_> = files.iter().filter_map(|path| path.file_name()).collect();
    assert_eq!(named, ["demo.json"], "only the installed demo says it");
    Ok(())
}

// TEST: TK-U-062
/// A name cut from a longer sentence shows that it goes on; one that is the whole of it doesn't.
#[tokio::test]
async fn tk_u_062_a_name_cut_from_the_first_words_says_so() -> TestResult {
    let server = Binary::start(&scenario(&json!(true))).await?;
    for (asked, name) in [
        (ASKED, "Write a short Python script that…"),
        (
            "Plan a trip to the, sea, please",
            "Plan a trip to the, sea…",
        ),
        ("Plan a trip to the sea", "Plan a trip to the sea"),
        ("Chart the totals.", "Chart the totals."),
    ] {
        assert_eq!(answer(&server, NAMING, asked, json!([])).await?, name);
    }
    Ok(())
}
