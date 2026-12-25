//! LLM-U-060: a tool is named before it is described, in the bytes that go out. JSON gives an object's keys no order, but
//! a server pastes a tool's text into the prompt as it came: with the description first and the name after it, some
//! models took one tool's description for another's (found on 23 Dec 2026).
use std::error::Error;

use serde_json::{Value, json};
use tqa_llm::{CompletionRequest, ContentPart, Message, Registry, Role, Route, ToolSpec};

type TestResult = Result<(), Box<dyn Error>>;

fn route(protocol: &str) -> Result<Route, Box<dyn Error>> {
    // Prompt caching marks the last tool with a key of its own.
    let cache = if protocol == "anthropic_messages" {
        "cache_hint='anthropic_cache_control'\n"
    } else {
        ""
    };
    let registry = Registry::from_toml(&format!(
        "[[routes]]\nname='r'\nprotocol='{protocol}'\nbase_url='https://models.example/v1'\nmodel='m'\n\
         max_output=1000\n{cache}"
    ))?;
    Ok(registry.get("r").ok_or("missing route")?.clone())
}

fn request() -> CompletionRequest {
    let tool = |name: &str, description: &str| ToolSpec {
        name: name.into(),
        description: description.into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string", "description": "Where"}}}),
        strict: false,
    };
    CompletionRequest {
        messages: vec![Message {
            role: Role::User,
            content: vec![ContentPart::Text("hi".into())],
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
        }],
        tools: vec![
            tool("read", "Reads a file."),
            tool("write", "Writes a file."),
        ],
        reasoning_effort: None,
        max_output: None,
        temperature: None,
        stop: vec![],
        metadata: std::collections::BTreeMap::new(),
        declare_tools: false,
        run_id: None,
    }
}

// TEST: LLM-U-060
#[test]
fn llm_u_060_each_protocol_names_a_tool_before_it_describes_it() -> TestResult {
    for (protocol, begins) in [
        (
            "openai_chat",
            r#"{"type":"function","function":{"name":"NAME","description":"#,
        ),
        (
            "openai_responses",
            r#"{"type":"function","name":"NAME","description":"#,
        ),
        ("anthropic_messages", r#"{"name":"NAME","description":"#),
    ] {
        let sent = String::from_utf8(tqa_llm::encode_request(&route(protocol)?, &request())?)?;
        for name in ["read", "write"] {
            let begins = begins.replace("NAME", name);
            assert!(sent.contains(&begins), "{protocol} {name}: {sent}");
        }
        assert!(
            sent.find("Reads a file.") < sent.find("Writes a file."),
            "the tools themselves keep their order"
        );
        // Nothing is lost on the way: the last tool still carries its cache mark, each its schema.
        let body: Value = serde_json::from_str(&sent)?;
        let last = &body["tools"][1];
        assert_eq!(
            last.get("cache_control").is_some(),
            protocol == "anthropic_messages",
            "{protocol}: {last}"
        );
        let definition = last.get("function").unwrap_or(last);
        let schema = definition
            .get("parameters")
            .or(definition.get("input_schema"));
        assert_eq!(
            schema,
            Some(&request().tools[1].parameters),
            "{protocol}: {last}"
        );
    }
    Ok(())
}

const CHAT: &str = r#"{"max_tokens":1000,"messages":[{"content":"hi","role":"user"}],"model":"m","parallel_tool_calls":false,"stream":true,"stream_options":{"include_usage":true},"tools":[{"type":"function","function":{"name":"read","description":"Reads a file.","parameters":{"properties":{"path":{"description":"Where","type":"string"}},"type":"object"},"strict":false}},{"type":"function","function":{"name":"write","description":"Writes a file.","parameters":{"properties":{"path":{"description":"Where","type":"string"}},"type":"object"},"strict":false}}]}"#;
const RESPONSES: &str = r#"{"input":[{"content":"hi","role":"user","type":"message"}],"max_output_tokens":1000,"model":"m","parallel_tool_calls":false,"store":false,"stream":true,"tools":[{"type":"function","name":"read","description":"Reads a file.","parameters":{"properties":{"path":{"description":"Where","type":"string"}},"type":"object"},"strict":false},{"type":"function","name":"write","description":"Writes a file.","parameters":{"properties":{"path":{"description":"Where","type":"string"}},"type":"object"},"strict":false}]}"#;
const MESSAGES: &str = r#"{"max_tokens":1000,"messages":[{"content":[{"cache_control":{"type":"ephemeral"},"text":"hi","type":"text"}],"role":"user"}],"model":"m","stream":true,"tool_choice":{"disable_parallel_tool_use":true,"type":"auto"},"tools":[{"name":"read","description":"Reads a file.","input_schema":{"properties":{"path":{"description":"Where","type":"string"}},"type":"object"}},{"name":"write","description":"Writes a file.","cache_control":{"type":"ephemeral"},"input_schema":{"properties":{"path":{"description":"Where","type":"string"}},"type":"object"}}]}"#;

// TEST: LLM-U-060
/// One whole request of each protocol, written out by hand: other tests compare with what `encode_body` writes, so its
/// order is held here.
#[test]
fn llm_u_060_a_whole_request_of_each_protocol_goes_out_byte_for_byte() -> TestResult {
    for (protocol, whole) in [
        ("openai_chat", CHAT),
        ("openai_responses", RESPONSES),
        ("anthropic_messages", MESSAGES),
    ] {
        let sent = String::from_utf8(tqa_llm::encode_request(&route(protocol)?, &request())?)?;
        assert_eq!(sent, whole, "{protocol}");
    }
    Ok(())
}
