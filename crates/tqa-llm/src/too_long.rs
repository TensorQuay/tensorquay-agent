//! Whether a model server refused a request for its length, and what it counted (LLM-U-066). No two servers say it alike, and
//! none has a status of its own for it.
use crate::LlmError;

/// A refusal for the length of the conversation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TooLong {
    /// The largest number in the server's words: its own count where it names one, else perhaps its limit; the caller, who
    /// knows the window, tells them apart.
    pub largest: Option<u64>,
}

impl LlmError {
    /// `Some` when the server refused the request because the conversation is too long for the model.
    #[must_use]
    pub fn too_long(&self) -> Option<TooLong> {
        let words = match self {
            Self::Http {
                status: 400 | 413 | 422,
                body_excerpt,
            } => body_excerpt.clone(),
            Self::Model { code, message } => {
                format!("{code} {}", message.as_deref().unwrap_or_default())
            }
            _ => return None,
        };
        let words = words.to_ascii_lowercase();
        says_so(&words).then(|| TooLong {
            largest: largest(&words),
        })
    }
}

/// Whether `words` (in small letters) are about the length of the conversation: `context_length_exceeded`, "maximum context
/// length", "exceeds the available context size", "prompt is too long: 210000 tokens", "58815 prompt tokens (at most
/// 32767)", "input is too long for requested model", `max_prompt_tokens`. Not one overlong string in the request, such as
/// a call's identifier.
fn says_so(words: &str) -> bool {
    let has = |part: &str| words.contains(part);
    let context = ["length", "size", "window"]
        .iter()
        .any(|what| has(&format!("context_{what}")) || has(&format!("context {what}")));
    let limit = ["at most", "maximum", "exceed", "limit", "longer than"]
        .iter()
        .any(|word| has(word));
    let long = has("too long") && !has("string too long");
    context
        || long && ["token", "prompt", "input"].iter().any(|word| has(word))
        || has("prompt tokens") && limit
        || has("maximum prompt")
        || has("max_prompt_tokens")
        || has("too many tokens")
}

/// The largest whole number in `words`; a comma between digits belongs to it.
fn largest(words: &str) -> Option<u64> {
    let bytes = words.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let mut numbers = Vec::new();
    let mut number: Option<u64> = None;
    for at in 0..=bytes.len() {
        if digit(at) {
            let value = u64::from(bytes[at] - b'0');
            number = Some(number.unwrap_or(0).saturating_mul(10).saturating_add(value));
        } else if bytes.get(at) != Some(&b',') || at == 0 || !digit(at - 1) || !digit(at + 1) {
            numbers.extend(number.take());
        }
    }
    numbers.into_iter().max()
}

#[cfg(test)]
#[path = "too_long_tests.rs"]
mod tests;
