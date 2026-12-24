//! LLM-C-033: a sound as each protocol documents it, in the person's message and on a tool's result, and a refusal
//! before anything is sent wherever the route, its protocol or the format doesn't allow it. Responses takes
//! `input_audio` with a data URL and refuses the Chat form (measured on 25 Dec 2026); Chat Completions takes
//! `input_audio` with the bytes and a format name; Messages has no sound block.
use serde_json::{Value, json};
use std::error::Error;
use tqa_llm::{CompletionRequest, ContentPart, Message, Registry, Role, ToolCall, encode_request};
use tqa_types::AudioMediaType;

type TestResult = Result<(), Box<dyn Error>>;

const SOUND: [u8; 4] = [1, 2, 3, 4];
const BASE64: &str = "AQIDBA==";

fn route(protocol: &str, hearing: bool) -> Result<tqa_llm::Route, Box<dyn Error>> {
    let registry = Registry::from_toml(&format!(
        "[[routes]]\nname='test'\nprotocol='{protocol}'\nbase_url='http://127.0.0.1:9/v1'\nmodel='m'\n\
         auth={{kind='none'}}\nmax_output=100\nvision=true\nhearing={hearing}\n"
    ))?;
    Ok(registry.get("test").ok_or("missing route")?.clone())
}

fn message(role: Role, text: &str, sound: Option<AudioMediaType>) -> Message {
    let mut content = vec![ContentPart::Text(text.into())];
    content.extend(sound.map(|media_type| ContentPart::Audio {
        media_type,
        data: SOUND.to_vec(),
    }));
    Message {
        role,
        content,
        tool_calls: vec![],
        tool_call_id: None,
        name: None,
    }
}

fn asked(kind: AudioMediaType) -> CompletionRequest {
    CompletionRequest {
        messages: vec![message(Role::User, "What is said?", Some(kind))],
        ..CompletionRequest::default()
    }
}

/// Two reads in one step, the first of a sound.
fn read(kind: AudioMediaType) -> CompletionRequest {
    let mut step = message(Role::Assistant, "", None);
    let call = |id: &str| ToolCall {
        id: id.into(),
        name: "read_file".into(),
        arguments: r#"{"path":"a"}"#.into(),
    };
    step.tool_calls = vec![call("c1"), call("c2")];
    let mut heard = message(Role::Tool, "[sound file]", Some(kind));
    heard.tool_call_id = Some("c1".into());
    let mut text = message(Role::Tool, "contents", None);
    text.tool_call_id = Some("c2".into());
    CompletionRequest {
        messages: vec![message(Role::User, "Listen.", None), step, heard, text],
        ..CompletionRequest::default()
    }
}

fn body(protocol: &str, request: &CompletionRequest) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::from_slice(&encode_request(
        &route(protocol, true)?,
        request,
    )?)?)
}

// TEST: LLM-C-033
#[test]
fn llm_c_033_responses_sends_a_data_url_in_a_user_message() -> TestResult {
    for (kind, name) in [
        (AudioMediaType::Ogg, "audio/ogg"),
        (AudioMediaType::Wav, "audio/wav"),
        (AudioMediaType::Mp3, "audio/mpeg"),
        (AudioMediaType::M4a, "audio/mp4"),
    ] {
        let part = json!({"type":"input_audio","audio_url":format!("data:{name};base64,{BASE64}")});
        let body = body("openai_responses", &asked(kind))?;
        assert_eq!(
            body["input"],
            json!([{"type":"message","role":"user","content":[
                {"type":"input_text","text":"What is said?"}, part]}])
        );
    }
    let body = body("openai_responses", &read(AudioMediaType::Ogg))?;
    let input = body["input"].as_array().ok_or("no input")?;
    assert_eq!(input[3]["output"], json!("[sound file]"));
    assert_eq!(input[4]["output"], json!("contents"));
    assert_eq!(
        input[5],
        json!({"type":"message","role":"user","content":[
            {"type":"input_text","text":"The sound from the result of tool call c1:"},
            {"type":"input_audio","audio_url":format!("data:audio/ogg;base64,{BASE64}")}]}),
        "after the run of results, which take text only"
    );
    Ok(())
}

// TEST: LLM-C-033
#[test]
fn llm_c_033_chat_sends_the_bytes_and_a_format_name() -> TestResult {
    for (kind, format) in [(AudioMediaType::Wav, "wav"), (AudioMediaType::Mp3, "mp3")] {
        let part = json!({"type":"input_audio","input_audio":{"data":BASE64,"format":format}});
        let body = body("openai_chat", &asked(kind))?;
        assert_eq!(
            body["messages"],
            json!([{"role":"user","content":[{"type":"text","text":"What is said?"}, part]}])
        );
    }
    let body = body("openai_chat", &read(AudioMediaType::Wav))?;
    assert_eq!(body["messages"][2]["content"], json!("[sound file]"));
    assert_eq!(
        body["messages"][4],
        json!({"role":"user","content":[
            {"type":"text","text":"The sound from the result of tool call c1:"},
            {"type":"input_audio","input_audio":{"data":BASE64,"format":"wav"}}]})
    );
    Ok(())
}

// TEST: LLM-C-033
#[test]
fn llm_c_033_a_sound_the_route_cant_take_is_refused_never_left_out() -> TestResult {
    let refusal = |route: &tqa_llm::Route, request: &CompletionRequest| {
        encode_request(route, request)
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default()
    };
    for (protocol, kind) in [
        ("openai_chat", AudioMediaType::Ogg),
        ("openai_chat", AudioMediaType::M4a),
        ("openai_chat", AudioMediaType::Flac),
        ("openai_responses", AudioMediaType::Flac),
    ] {
        for request in [asked(kind), read(kind)] {
            let said = refusal(&route(protocol, true)?, &request);
            assert!(
                said.contains("does not take this sound format"),
                "{protocol} {kind:?}: {said}"
            );
        }
    }
    for protocol in ["openai_chat", "openai_responses"] {
        for request in [asked(AudioMediaType::Wav), read(AudioMediaType::Wav)] {
            let said = refusal(&route(protocol, false)?, &request);
            assert!(
                said.contains("does not accept sound input"),
                "{protocol}: {said}"
            );
        }
    }
    // Messages, even on a route whose setting was forced on past the registry.
    let mut messages = route("anthropic_messages", false)?;
    messages.hearing = true;
    for request in [asked(AudioMediaType::Wav), read(AudioMediaType::Wav)] {
        let said = refusal(&messages, &request);
        assert!(said.contains("has no sound input"), "{said}");
    }
    Ok(())
}

// TEST: LLM-C-033
#[test]
fn llm_c_033_the_setting_is_refused_on_messages_and_left_out_of_a_record_when_off() -> TestResult {
    let refused = route("anthropic_messages", true)
        .err()
        .ok_or("a protocol without sound can't be set to hear")?;
    assert!(refused.to_string().contains("has no sound"), "{refused}");
    let record = |hearing| -> Result<Value, Box<dyn Error>> {
        let route = route("openai_responses", hearing)?;
        Ok(serde_json::to_value(tqa_llm::RouteConfig::from(route))?)
    };
    assert_eq!(record(true)?["hearing"], json!(true));
    assert!(
        record(false)?.get("hearing").is_none(),
        "a stored record keeps its bytes, and with them its check"
    );
    Ok(())
}
