//! LLM-U-069: a user message right behind a tool's result, as each protocol sends it: the notice after an empty answer
//! (CTX-U-046), and the person's next message after a run that ended without words (CORE-E-084).
use serde_json::{Value, json};
use std::error::Error;
use tqa_llm::{CompletionRequest, ContentPart, Message, Registry, Role, ToolCall, encode_request};

type TestResult = Result<(), Box<dyn Error>>;

const SAID: &str = "[The last reply was empty.]";

fn message(role: Role, text: &str) -> Message {
    Message {
        role,
        content: vec![ContentPart::Text(text.into())],
        tool_calls: vec![],
        tool_call_id: None,
        name: None,
    }
}

fn body(protocol: &str) -> Result<Value, Box<dyn Error>> {
    let registry = Registry::from_toml(&format!(
        "[[routes]]\nname='test'\nprotocol='{protocol}'\nbase_url='http://127.0.0.1:9/v1'\nmodel='m'\n\
         auth={{kind='none'}}\nmax_output=100\n"
    ))?;
    let mut asked = message(Role::Assistant, "");
    asked.tool_calls = vec![ToolCall {
        id: "c1".into(),
        name: "read_file".into(),
        arguments: r#"{"path":"a"}"#.into(),
    }];
    let mut result = message(Role::Tool, "contents");
    result.tool_call_id = Some("c1".into());
    let request = CompletionRequest {
        messages: vec![
            message(Role::User, "Look."),
            asked,
            result,
            message(Role::User, SAID),
        ],
        ..CompletionRequest::default()
    };
    let route = registry.get("test").ok_or("missing route")?;
    Ok(serde_json::from_slice(&encode_request(route, &request)?)?)
}

// TEST: LLM-U-069
#[test]
fn llm_u_069_words_behind_a_result_are_the_users_last_turn() -> TestResult {
    let chat = body("openai_chat")?;
    let turns = chat["messages"].as_array().ok_or("no messages")?;
    let roles: Vec<_> = turns.iter().map(|turn| turn["role"].clone()).collect();
    assert_eq!(roles, ["user", "assistant", "tool", "user"], "{chat}");
    assert_eq!(turns[3]["content"], SAID);

    // Turns alternate here, so the words stand in the result's own turn, behind it.
    let messages = body("anthropic_messages")?;
    let turns = messages["messages"].as_array().ok_or("no messages")?;
    let roles: Vec<_> = turns.iter().map(|turn| turn["role"].clone()).collect();
    assert_eq!(roles, ["user", "assistant", "user"], "{messages}");
    let blocks = turns[2]["content"].as_array().ok_or("no blocks")?;
    assert_eq!(blocks[0]["type"], "tool_result", "{messages}");
    assert_eq!(blocks[1]["text"], SAID, "{messages}");

    let responses = body("openai_responses")?;
    let input = responses["input"].as_array().ok_or("no input")?;
    let last = input.last().ok_or("empty input")?;
    assert_eq!(input[input.len() - 2]["type"], "function_call_output");
    assert_eq!(last["role"], json!("user"), "{responses}");
    assert!(last["content"].to_string().contains(SAID), "{responses}");
    Ok(())
}
