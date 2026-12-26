//! An error a server sends inside its stream, on Responses and Chat Completions: by its code, or by its type when the
//! code says nothing (LLM-U-059, LLM-U-061, LLM-U-062).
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
/// failure that passes is one if either says so. A limit, an overload, a failure and a refusal keep their message, sanitised and
/// apart from the error's text, since it can echo prompt content: the person reads why, as for an HTTP refusal.
/// Account and billing codes are permanent, so they never trigger a route switch.
pub(crate) fn read(
    code: Option<&Value>,
    kind: Option<&Value>,
    message: Option<&Value>,
) -> LlmError {
    let status = code.and_then(|code| code.as_u64().or_else(|| code.as_str()?.parse().ok()));
    if let Some(error) = status.and_then(|status| passing_status(status, message)) {
        return error;
    }
    let (code, kind) = (word(code), word(kind));
    [code, kind]
        .into_iter()
        .flatten()
        .find_map(|word| passing_word(word, message))
        .unwrap_or_else(|| LlmError::refused_in_stream(code.or(kind).unwrap_or("unknown"), message))
}

/// The failure an HTTP status names when asking again may help.
fn passing_status(status: u64, message: Option<&Value>) -> Option<LlmError> {
    match status {
        429 => Some(LlmError::limited_in_stream(message)),
        529 => Some(LlmError::overloaded_in_stream(message)),
        500..=599 => Some(LlmError::failed_in_stream(message)),
        _ => None,
    }
}

/// The failure a server's own word names when asking again may help. An overload is kept apart from a failure, which may
/// be the request's doing (CORE-U-102).
fn passing_word(word: &str, message: Option<&Value>) -> Option<LlmError> {
    match word {
        "rate_limit_exceeded" | "rate_limit_error" => Some(LlmError::limited_in_stream(message)),
        "overloaded" | "overloaded_error" | "server_is_overloaded" => {
            Some(LlmError::overloaded_in_stream(message))
        }
        "server_error" | "internal_error" | "service_unavailable" => {
            Some(LlmError::failed_in_stream(message))
        }
        _ => None,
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
