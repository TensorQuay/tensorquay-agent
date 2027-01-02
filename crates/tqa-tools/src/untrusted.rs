//! The untrusted-content marker (ADR-0014 point 10): what a tool returns from outside the conversation (a web page, a
//! channel message) goes in a delimited block the model is told is data, never instructions.
//!
//! The closing tag carries an id that the body can't hold: random bytes go into its hash, which this program draws once and
//! tells nobody. Without them whoever writes the body could work the id out beforehand: a page holds many closing tags, and
//! only one of them has to be right (SEC-074). Only the closing tag with the block's id ends it. The same words from the
//! same place give the same block while the program runs: only so does a run see that nothing new comes, and a request holds
//! them once (CORE-E-069). Who learns the id of one block knows none of another: a body with that id in it has its own.
//!
//! A model doesn't always look at the id: it took a closing tag without one, in the middle of a stranger's line, for the
//! block's end. So whatever in a body looks like one of our tags has its `<` written as `&lt;` (SEC-075). That makes a
//! block harder to forge; words that only claim to come from somebody else stay as they are.

use crate::ToolError;
use rand::TryRngCore;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// The block's tag name.
const TAG: &str = "untrusted-content";

/// Wraps `body` in an untrusted-content block with its `source` (for example `web` or `channel`) and `attributes`, in
/// the order given. The body is kept as it came but for the `<` of what looks like one of our tags; attribute values
/// are escaped.
///
/// # Errors
/// Refuses a source or an attribute name outside `[a-z_]{1,32}`, so a caller can't add an attribute by accident.
pub fn wrap(source: &str, attributes: &[(&str, &str)], body: &str) -> Result<String, ToolError> {
    marked(TAG, source, attributes, body, secret()?)
}

/// As [`wrap`] without attributes, with an id that `salt` goes into, which whoever writes the body doesn't know: so they
/// can't work the id out beforehand, however long they try. For a block that must be the same each time it is made.
///
/// # Errors
/// As [`wrap`].
pub fn wrap_salted(source: &str, body: &str, salt: &[u8; 16]) -> Result<String, ToolError> {
    marked(TAG, source, &[], body, salt)
}

/// Wraps a signed-in person's words, as an agent team's `person_answer` or `person_message` reaches the lead (ADR-0034,
/// PROTO-U-023): marked as a person's, never as an agent's untrusted content, and closed the same way, so a body can't
/// end the block.
///
/// # Errors
/// As [`wrap`].
pub fn person(attributes: &[(&str, &str)], body: &str) -> Result<String, ToolError> {
    marked(PERSON_TAG, "person", attributes, body, secret()?)
}

/// This program's random bytes, drawn with its first block.
fn secret() -> Result<&'static [u8; 16], ToolError> {
    static SECRET: OnceLock<[u8; 16]> = OnceLock::new();
    if let Some(drawn) = SECRET.get() {
        return Ok(drawn);
    }
    let mut bytes = [0_u8; 16];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| ToolError::Io("the system gave no random bytes".to_owned()))?;
    // Two first blocks at once: both take the one that was kept.
    Ok(SECRET.get_or_init(|| bytes))
}

/// A signed-in person's block's tag name.
const PERSON_TAG: &str = "signed-in-person";

fn marked(
    tag: &str,
    source: &str,
    attributes: &[(&str, &str)],
    body: &str,
    salt: &[u8],
) -> Result<String, ToolError> {
    if !valid_name(source) || attributes.iter().any(|(name, _)| !valid_name(name)) {
        return Err(ToolError::invalid(
            "",
            "untrusted-content names are 1 to 32 lower-case letters or underscores",
        ));
    }
    // Made of the words as they came, so that a salted block of theirs keeps one id.
    let id = block_id(source, attributes, body, salt);
    let body = harmless(body);
    let mut open = format!("<{tag} source=\"{source}\"");
    for (name, value) in attributes {
        open.push(' ');
        open.push_str(name);
        open.push_str("=\"");
        open.push_str(&escape(value));
        open.push('"');
    }
    Ok(format!("{open} id=\"{id}\">\n{body}\n</{tag} id=\"{id}\">"))
}

/// `body` with the `<` of whatever looks like one of our tags as `&lt;`, so that no such tag stands in it. Every other byte,
/// a page's HTML and code among them, stays as it came.
fn harmless(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some((before, after)) = rest.split_once('<') {
        out.push_str(before);
        out.push_str(if begins_like_ours(after) { "&lt;" } else { "<" });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Whether what follows a `<` reads as one of our two tags, opening or closing: its whole name, in small or capital letters,
/// also with spaces before it, and whether or not a `>` follows, since a body may be cut off there.
fn begins_like_ours(after: &str) -> bool {
    let name = after.trim_start();
    let name = name.strip_prefix('/').unwrap_or(name).trim_start();
    [TAG, PERSON_TAG].into_iter().any(|tag| {
        name.split_at_checked(tag.len())
            .is_some_and(|(start, next)| {
                start.eq_ignore_ascii_case(tag)
                    && !next.starts_with(|sign: char| {
                        sign.is_ascii_alphanumeric() || matches!(sign, '-' | '_')
                    })
            })
    })
}

fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
}

/// An attribute value that can't end its quotes or the tag, or break the line.
fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '"' => escaped.push_str("&quot;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\n' => escaped.push_str("&#10;"),
            '\r' => escaped.push_str("&#13;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// The first 16 hex digits of a hash over the length-prefixed source, attributes, body and salt.
fn block_id(source: &str, attributes: &[(&str, &str)], body: &str, salt: &[u8]) -> String {
    let mut hash = Sha256::new();
    let mut part = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    };
    part(source.as_bytes());
    for (name, value) in attributes {
        part(name.as_bytes());
        part(value.as_bytes());
    }
    part(body.as_bytes());
    part(salt);
    hash.finalize()
        .iter()
        .take(8)
        .fold(String::with_capacity(16), |mut id, byte| {
            id.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
            id.push(char::from_digit(u32::from(byte & 0x0f), 16).unwrap_or('0'));
            id
        })
}
