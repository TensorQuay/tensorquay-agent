//! LLM-U-066: a refusal for length is known by each server's words, and nothing else is taken for one.
use super::TooLong;
use crate::LlmError;

fn http(status: u16, body: &str) -> Option<TooLong> {
    LlmError::Http {
        status,
        body_excerpt: body.into(),
    }
    .too_long()
}

// TEST: LLM-U-066
#[test]
fn llm_u_066_a_refusal_for_length_is_known_with_its_count() {
    for (status, words, largest) in [
        (400, "58815 prompt tokens (at most 32767)", Some(58_815)),
        (
            400,
            "This model's maximum context length is 32,768 tokens. However, your messages resulted in 58,815 tokens.",
            Some(58_815),
        ),
        (400, "context_length_exceeded", None),
        (
            400,
            "prompt is too long: 210000 tokens > 200000 maximum",
            Some(210_000),
        ),
        (
            400,
            "request (9000 tokens) exceeds the available context size (8192 tokens)",
            Some(9_000),
        ),
        (413, "Input is too long for requested model.", None),
        (422, "max_prompt_tokens: 58815 given", Some(58_815)),
        (400, "the maximum prompt length is 32768", Some(32_768)),
    ] {
        assert_eq!(http(status, words), Some(TooLong { largest }), "{words}");
    }
    let model = LlmError::Model {
        code: "context_length_exceeded".into(),
        message: Some("Your input exceeds the context window of this model.".into()),
    };
    assert_eq!(model.too_long(), Some(TooLong { largest: None }));
}

// TEST: LLM-U-066
#[test]
fn llm_u_066_nothing_else_is_taken_for_one() {
    for (status, words) in [
        (400, "invalid tool schema: window size is not a string"),
        (
            400,
            "Invalid 'input[3].call_id': string too long. Expected a string with maximum length 64.",
        ),
        (400, "max_tokens must be at least 1"),
        (429, "too many tokens this minute, limit 30000"),
        (500, "prompt is too long: 210000 tokens"),
        (400, ""),
    ] {
        assert_eq!(http(status, words), None, "{status} {words}");
    }
    assert_eq!(LlmError::Protocol("context length".into()).too_long(), None);
}
