//! LLM-C-002/E-006: framing and typed wire messages at every byte boundary.

use super::{sse::Decoder, wire};
use crate::{FinishReason, LlmError, StreamChunk, StreamLimitKind};
use bytes::Bytes;
use serde_json::json;
use std::error::Error;

#[test]
fn llm_e_006_incremental_sse_preserves_multiline_unicode_and_comments() -> Result<(), Box<dyn Error>>
{
    let encoded = b"\r\n: keep-alive\r\nevent: completion\r\nid\r\ndata: {\"choices\":\r\ndata: [{\"delta\":{\"content\":\"\xe7\x95\x8c\xf0\x9f\x99\x82\"}}]}\r\n\r\ndata: [DONE]\r\n\r\n";
    for split in 1..encoded.len() {
        let mut decoder = Decoder::new(1024);
        let mut chunks = Vec::new();
        for bytes in encoded.chunks(split) {
            let mut bytes = Bytes::copy_from_slice(bytes);
            while !bytes.is_empty() && !decoder.done {
                chunks.extend(decoder.decode(&mut bytes)?);
            }
        }
        assert_eq!(chunks, [StreamChunk::TextDelta("界🙂".into())]);
        assert!(decoder.done);
    }
    Ok(())
}

#[test]
fn llm_e_006_invalid_utf8_json_and_oversized_events_are_typed() {
    for invalid in [b"data: \xff\n\n".as_slice(), b"data: {invalid}\n\n"] {
        assert!(matches!(
            Decoder::new(1024).decode(&mut Bytes::copy_from_slice(invalid)),
            Err(LlmError::Malformed(_))
        ));
    }
    assert!(matches!(
        Decoder::new(4).decode(&mut Bytes::from_static(b":1234\n\n")),
        Err(LlmError::StreamLimit {
            which: StreamLimitKind::SseEvent,
            max: 4
        })
    ));
}

#[test]
fn llm_c_002_finish_reasons_and_optional_usage() -> Result<(), Box<dyn Error>> {
    for (value, reason) in [
        ("stop", FinishReason::Stop),
        ("tool_calls", FinishReason::ToolCalls),
        ("length", FinishReason::Length),
        ("content_filter", FinishReason::ContentFilter),
        ("custom", FinishReason::Other("custom".into())),
    ] {
        assert_eq!(
            wire::decode(&json!({"choices":[{"finish_reason":value}]}).to_string())?,
            [StreamChunk::Finish(reason)]
        );
    }
    let chunks = wire::decode(&json!({"choices":[{"delta":{"reasoning":"plan","tool_calls":[{"index":1,"id":"a"}]}}],"usage":{"prompt_tokens":10,"completion_tokens":2,"prompt_tokens_details":{"cached_tokens":5},"completion_tokens_details":{"reasoning_tokens":1}}}).to_string())?;
    assert!(
        matches!(&chunks[..], [StreamChunk::ReasoningDelta(text), StreamChunk::ToolCallDelta { index: 1, id: Some(id), name: None, arguments_delta }, StreamChunk::Usage(usage)] if text == "plan" && id == "a" && arguments_delta.is_empty() && usage.cached_tokens == Some(5) && usage.reasoning_tokens == Some(1))
    );
    Ok(())
}

#[test]
fn llm_e_006_unknown_choices_and_tool_kinds_fail_closed() {
    for value in [
        json!({}),
        json!({"choices":[{"index":1}]}),
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"type":"unrecognized"}]}}]}),
    ] {
        assert!(matches!(
            wire::decode(&value.to_string()),
            Err(LlmError::Malformed(_))
        ));
    }
}

// TEST: LLM-U-061
/// A Chat server ends its stream with an error instead of a chunk: its own code, or its type or status, and its words.
#[test]
fn llm_u_061_an_error_in_the_stream_is_the_servers_own() -> Result<(), Box<dyn Error>> {
    let words = "could not parse image";
    for (error, code) in [
        (
            json!({"message":words,"type":"invalid_request_error","param":null,"code":null}),
            "invalid_request_error",
        ),
        (
            json!({"message":words,"type":"BadRequestError","param":null,"code":400}),
            "BadRequestError",
        ),
        (
            json!({"message":words,"code":"invalid_image"}),
            "invalid_image",
        ),
        (json!({"message":words}), "unknown"),
    ] {
        let read = wire::decode(&json!({"error":error}).to_string())
            .err()
            .ok_or("accepted")?;
        assert_eq!(
            read.to_string(),
            format!("protocol error: model error: {code}"),
            "{error}"
        );
        assert_eq!(read.provider_message().as_deref(), Some(words), "{error}");
        assert!(!read.retryable(), "{error}");
    }
    for (error, code) in [
        (
            json!({"message":words,"type":"Overloaded","code":429}),
            "rate_limited",
        ),
        (json!({"message":words,"code":502}), "unavailable"),
        (json!({"message":words,"code":"429"}), "rate_limited"),
        (json!({"message":words,"code":"529"}), "unavailable"),
        (
            json!({"message":words,"type":"overloaded_error"}),
            "unavailable",
        ),
        (
            json!({"message":words,"type":"server_error"}),
            "unavailable",
        ),
    ] {
        let read = wire::decode(&json!({"error":error}).to_string())
            .err()
            .ok_or("accepted")?;
        assert_eq!((read.code(), read.retryable()), (code, true), "{error}");
    }
    // Null, as some servers write it into every chunk, it says nothing.
    let chunk = json!({"error":null,"choices":[{"delta":{"content":"hi"}}]});
    assert_eq!(
        wire::decode(&chunk.to_string())?,
        [StreamChunk::TextDelta("hi".into())]
    );
    Ok(())
}

/// Decodes a whole Chat stream of `pieces` (each a data-field JSON value) and returns the chunks or the error.
fn stream(pieces: &[serde_json::Value]) -> Result<Vec<StreamChunk>, LlmError> {
    let mut wire = String::new();
    for piece in pieces {
        wire.push_str("data: ");
        wire.push_str(&piece.to_string());
        wire.push_str("\n\n");
    }
    wire.push_str("data: [DONE]\n\n");
    let mut decoder = Decoder::new(1 << 16);
    let mut bytes = Bytes::from(wire);
    let mut chunks = Vec::new();
    while !bytes.is_empty() && !decoder.done {
        chunks.extend(decoder.decode(&mut bytes)?);
    }
    Ok(chunks)
}

// TEST: LLM-U-063
/// A router whose provider fails after the first words ends the stream with a chunk that has both: `error`, and choices with
/// `finish_reason: "error"`. The event is the one `OpenRouter` documents (openrouter.ai/docs/api/reference/streaming and
/// .../errors-and-debugging, read on 25 Dec 2026). Taken as a chunk, half an answer counted as a whole one.
#[test]
fn llm_u_063_an_error_beside_the_last_choices_ends_the_stream() -> Result<(), Box<dyn Error>> {
    let half = json!({"choices":[{"index":0,"delta":{"content":"The total is"}}]});
    let last = |error: serde_json::Value| {
        json!({"id":"gen-abc123","object":"chat.completion.chunk","created":1_234_567_890,"model":"openai/gpt-4o",
            "provider":"OpenAI","error":error,
            "choices":[{"index":0,"delta":{"content":""},"finish_reason":"error"}]})
    };
    for (error, code, words) in [
        (
            json!({"code":429,"message":"Rate limit exceeded","metadata":{"error_type":"rate_limit_exceeded"}}),
            "rate_limited",
            Some("Rate limit exceeded"),
        ),
        (
            json!({"code":502,"message":"Provider disconnected unexpectedly"}),
            "unavailable",
            Some("Provider disconnected unexpectedly"),
        ),
        // The finish alone says that it failed.
        (serde_json::Value::Null, "unavailable", None),
    ] {
        let read = stream(&[half.clone(), last(error.clone())])
            .err()
            .ok_or("half an answer was taken as whole")?;
        assert_eq!((read.code(), read.retryable()), (code, true), "{error}");
        assert_eq!(read.provider_message().as_deref(), words, "{error}");
    }
    // A refusal isn't asked again, and an error counts whatever its choices say.
    let mut refused = last(json!({"code":403,"message":"Flagged"}));
    refused["choices"][0]["finish_reason"] = json!("stop");
    let read = stream(&[half.clone(), refused]).err().ok_or("accepted")?;
    assert!(!read.retryable());
    assert_eq!(read.provider_message().as_deref(), Some("Flagged"));
    // So does one whose code says nothing, but whose words do.
    let mut worded = half.clone();
    worded["error"] = json!({"code":0,"message":"Provider disconnected"});
    let read = stream(&[half.clone(), worded]).err().ok_or("accepted")?;
    assert_eq!(
        read.provider_message().as_deref(),
        Some("Provider disconnected")
    );
    // Filled in every chunk without a word, also in the one with the usage, it says nothing.
    for nothing in [
        json!(null),
        json!({}),
        json!(""),
        json!(false),
        json!(0),
        json!({"code":null,"message":null}),
        json!({"code":0,"message":""}),
        json!({"code":0,"message":"","failed":false,"metadata":{},"details":[]}),
    ] {
        let mut chunk = half.clone();
        chunk["error"] = nothing.clone();
        let used = json!({"error":nothing,"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":7}});
        let read = stream(&[chunk, used])?;
        assert!(
            matches!(&read[..], [StreamChunk::TextDelta(text), StreamChunk::Usage(usage)]
                if text == "The total is" && usage.completion_tokens == 7),
            "{nothing}"
        );
    }
    Ok(())
}

// TEST: LLM-U-063
/// What the failed call used is still counted by the gateway's meter.
#[test]
fn llm_u_063_the_failed_chunks_usage_counts() {
    let usage = json!({"prompt_tokens":120,"completion_tokens":7});
    for error in [
        json!({"code":502,"message":"Provider disconnected"}),
        json!(null),
    ] {
        let chunk = json!({"error":error,"usage":usage,
            "choices":[{"index":0,"delta":{"content":""},"finish_reason":"error"}]});
        let read =
            crate::relay_shaping::read_usage(crate::Protocol::OpenAiChat, &chunk.to_string());
        assert_eq!(
            read.map(|usage| (usage.prompt_tokens, usage.completion_tokens)),
            Some((120, 7)),
            "{error}"
        );
    }
}

fn call(
    id: Option<&str>,
    name: Option<&str>,
    arguments: &str,
    index: Option<u32>,
) -> serde_json::Value {
    let mut call = json!({"type":"function","function":{"arguments":arguments}});
    if let Some(id) = id {
        call["id"] = json!(id);
    }
    if let Some(name) = name {
        call["function"]["name"] = json!(name);
    }
    if let Some(index) = index {
        call["index"] = json!(index);
    }
    json!({"choices":[{"index":0,"delta":{"tool_calls":[call]}}]})
}

#[test]
fn llm_u_042_a_single_tool_call_without_index_is_call_zero() -> Result<(), Box<dyn Error>> {
    // Whole in one piece, as some compatible endpoints stream it, with usage in the same piece.
    let mut whole = call(Some("c1"), Some("read_file"), "{\"path\":\"a\"}", None);
    whole["choices"][0]["finish_reason"] = json!("stop");
    whole["usage"] = json!({"prompt_tokens":7,"completion_tokens":3});
    let chunks = stream(&[whole.clone()])?;
    assert_eq!(
        chunks[0],
        StreamChunk::ToolCallDelta {
            index: 0,
            id: Some("c1".into()),
            name: Some("read_file".into()),
            arguments_delta: "{\"path\":\"a\"}".into(),
        }
    );
    assert!(
        chunks
            .iter()
            .any(|chunk| matches!(chunk, StreamChunk::Usage(usage) if usage.prompt_tokens == 7))
    );
    // The relay's usage reader, one piece at a time, still reads the usage.
    assert_eq!(
        crate::relay_shaping::read_usage(crate::Protocol::OpenAiChat, &whole.to_string())
            .map(|usage| usage.completion_tokens),
        Some(3)
    );
    // Split: the id and name first, then argument fragments without an id.
    let chunks = stream(&[
        call(Some("c1"), Some("read_file"), "{\"path\"", None),
        call(None, None, ":\"a\"}", None),
    ])?;
    assert!(
        chunks
            .iter()
            .all(|chunk| matches!(chunk, StreamChunk::ToolCallDelta { index: 0, .. })),
        "{chunks:?}"
    );
    // Later pieces that repeat call 0's id continue it, even when they repeat its name too.
    let chunks = stream(&[
        call(Some("c1"), Some("read_file"), "{\"path\"", None),
        call(Some("c1"), Some("read_file"), ":\"a\"}", None),
    ])?;
    assert!(
        chunks
            .iter()
            .all(|chunk| matches!(chunk, StreamChunk::ToolCallDelta { index: 0, .. })),
        "{chunks:?}"
    );
    Ok(())
}

#[test]
fn llm_u_042_several_calls_without_index_are_refused_never_guessed() -> Result<(), Box<dyn Error>> {
    for pieces in [
        // A second call without an index.
        vec![
            call(Some("c1"), Some("a"), "{}", None),
            call(Some("c2"), Some("b"), "{}", None),
        ],
        // Two in one piece.
        vec![json!({"choices":[{"index":0,"delta":{"tool_calls":[
            {"id":"c1","type":"function","function":{"name":"a","arguments":"{}"}},
            {"id":"c2","type":"function","function":{"name":"b","arguments":"{}"}}]}}]})],
        // A later piece without an id but with a name, once call 0 has one: a new call, not more of call 0.
        vec![
            call(Some("c1"), Some("a"), "{}", None),
            call(None, Some("b"), "{}", None),
        ],
        vec![
            call(Some("c1"), Some("a"), "{}", None),
            call(None, Some("a"), "{}", None),
        ],
        // Mixed with indexed calls, either order.
        vec![
            call(Some("c1"), Some("a"), "{}", Some(0)),
            call(Some("c2"), Some("b"), "{}", None),
        ],
        vec![
            call(Some("c1"), Some("a"), "{}", None),
            call(Some("c2"), Some("b"), "{}", Some(1)),
        ],
    ] {
        let result = stream(&pieces);
        let Err(LlmError::Malformed(message)) = &result else {
            return Err(format!("{pieces:?}: {result:?}").into());
        };
        assert!(message.contains("without an index"), "{message}");
    }
    Ok(())
}

/// The `chat.tool_call_extra` item for `call_id` holding `extra` (ADR-0027, Chat tool-call extras).
fn extra_item(call_id: &str, extra: &serde_json::Value) -> StreamChunk {
    StreamChunk::ReasoningState(
        json!({"type":"chat.tool_call_extra","call_id":call_id,"extra_content":extra}).to_string(),
    )
}

fn states(chunks: &[StreamChunk]) -> Vec<StreamChunk> {
    chunks
        .iter()
        .filter(|chunk| matches!(chunk, StreamChunk::ReasoningState(_)))
        .cloned()
        .collect()
}

#[test]
fn llm_u_043_a_tool_calls_extra_content_is_kept_per_call() -> Result<(), Box<dyn Error>> {
    let signed = json!({"google":{"thought_signature":"opaque-1"}});
    let other = json!({"vendor":{"sig":"opaque-2"}});
    // In the call's own piece, without an index.
    let mut whole = call(Some("c1"), Some("read_file"), "{}", None);
    whole["choices"][0]["delta"]["tool_calls"][0]["extra_content"] = signed.clone();
    assert_eq!(states(&stream(&[whole])?), [extra_item("c1", &signed)]);
    // In a later piece than the id, by index; and before the id, held until it comes.
    let mut late = call(None, None, "}", Some(0));
    late["choices"][0]["delta"]["tool_calls"][0]["extra_content"] = signed.clone();
    assert_eq!(
        states(&stream(&[
            call(Some("c1"), Some("a"), "{", Some(0)),
            late.clone()
        ])?),
        [extra_item("c1", &signed)]
    );
    let mut early = call(None, Some("a"), "{", Some(0));
    early["choices"][0]["delta"]["tool_calls"][0]["extra_content"] = signed.clone();
    assert_eq!(
        states(&stream(&[early, call(Some("c1"), None, "}", Some(0))])?),
        [extra_item("c1", &signed)]
    );
    // Parallel calls each keep their own.
    let mut first = call(Some("c1"), Some("a"), "{}", Some(0));
    first["choices"][0]["delta"]["tool_calls"][0]["extra_content"] = signed.clone();
    let mut second = call(Some("c2"), Some("b"), "{}", Some(1));
    second["choices"][0]["delta"]["tool_calls"][0]["extra_content"] = other.clone();
    assert_eq!(
        states(&stream(&[first, second])?),
        [extra_item("c1", &signed), extra_item("c2", &other)]
    );
    // Nothing kept without an extra, or with one that is not an object.
    assert!(states(&stream(&[call(Some("c1"), Some("a"), "{}", None)])?).is_empty());
    let mut odd = call(Some("c1"), Some("a"), "{}", None);
    odd["choices"][0]["delta"]["tool_calls"][0]["extra_content"] = json!("text");
    assert!(states(&stream(&[odd])?).is_empty());
    Ok(())
}
