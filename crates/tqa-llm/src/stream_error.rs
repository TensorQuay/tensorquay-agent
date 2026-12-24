//! An error a server sends inside its stream, on Responses and Chat Completions: by its code, or by its type when the
//! code says nothing (LLM-U-059, LLM-U-061).
use serde_json::Value;

use crate::LlmError;

/// The longest code or type kept from a stream error; anything else is reported as `unknown`.
const MAX_CODE_BYTES: usize = 64;

/// Maps the error in `error`, an object with `code`, `type` and `message`, or the server's words alone.
pub(crate) fn nested(error: &Value) -> LlmError {
    if error.is_string() {
        return LlmError::refused_in_stream("unknown", Some(error));
    }
    read(error.get("code"), error.get("type"), error.get("message"))
}

/// Maps a stream error by its code, which some servers leave null or give as an HTTP status, or else by its type. A
/// refusal keeps its message too, sanitised and apart from the error's text, since it can echo prompt content: the
/// person reads why, as for an HTTP refusal. Account and billing codes are permanent, so they never trigger a route
/// switch.
pub(crate) fn read(
    code: Option<&Value>,
    kind: Option<&Value>,
    message: Option<&Value>,
) -> LlmError {
    match code.and_then(Value::as_u64) {
        Some(429) => return LlmError::RateLimited { retry_after: None },
        Some(500..=599) => return LlmError::Unavailable { retry_after: None },
        _ => {}
    }
    match word(code).or_else(|| word(kind)).unwrap_or("unknown") {
        "rate_limit_exceeded" | "rate_limit_error" => LlmError::RateLimited { retry_after: None },
        "server_error" | "internal_error" | "overloaded" | "server_is_overloaded" => {
            LlmError::Unavailable { retry_after: None }
        }
        code => LlmError::refused_in_stream(code, message),
    }
}

/// A bare token, safe to name in an error's text.
fn word(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|word| {
        !word.is_empty()
            && word.len() <= MAX_CODE_BYTES
            && word
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    })
}
