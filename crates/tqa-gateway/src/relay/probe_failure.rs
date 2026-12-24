//! What Check route says about an answer that failed while it was read: a refusal the server put inside its stream is the
//! server's own, with its words (GW-U-314); anything else is an answer the check couldn't read.
use secrecy::SecretString;
use tqa_llm::LlmError;

use super::probe::{Failure, bounded, fail};

/// The named failure of a stream that ended in `error`, redacted and bounded.
pub(super) fn unread(error: &LlmError, secret: Option<&SecretString>) -> Failure {
    let code = match error {
        LlmError::Timeout(_) => return fail("timeout"),
        // Arguments the stream can't assemble into JSON (broken, or cut off at the output limit) are the model's
        // tool call, not the server's protocol: a local model writing broken JSON reads as such.
        LlmError::ToolArgsInvalid { .. } | LlmError::ToolArgsCut { .. } => "bad_tool_call",
        LlmError::Model { .. } => "upstream_error",
        _ => "protocol_error",
    };
    Failure {
        excerpt: error.provider_message().map(|said| bounded(&said, secret)),
        detail: Some(bounded(&error.to_string(), secret)),
        ..fail(code)
    }
}

/// Whether the answer began and then failed: it couldn't be read, or the server refused inside it. A refusal with a
/// status of its own isn't one.
pub(super) fn after_it_began(failure: &Failure) -> bool {
    match failure.code {
        "protocol_error" | "bad_tool_call" => true,
        "upstream_error" => failure.status.is_none(),
        _ => false,
    }
}
