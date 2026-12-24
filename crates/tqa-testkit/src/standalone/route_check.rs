//! The gateway's route check (its fixed probe conversation, tqa-gateway `relay/probe.rs`), answered by the fake itself
//! with the check's own nonce (TK-U-037), so a stack's check says Verified whatever the scenario. The check is known by
//! its one tool, `probe_echo` or `probe_lines` (or none, on a route without native tools), and its fixed user message;
//! a task never offers those tools, and a request that offers one with any other message goes to the scenario. On a
//! route that sees or hears the check also sends a small picture or a few beeps (GW-U-314): the fake answers what it
//! finds in the bytes it was sent, so a gateway that lost them fails its check here too (TK-U-064).
use super::scenario::Answer;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;

/// The start of the gateway's two questions (tqa-gateway `relay/probe_senses.rs`).
const PICTURE_QUESTION: &str = "Connectivity test. The picture's left half ";
const SOUND_QUESTION: &str = "Connectivity test. How many beeps ";
/// What the model answers when it got no picture or no sound.
const NONE: &str = "none";
const ECHO: &str = "probe_echo";
const LINES: &str = "probe_lines";
const ECHO_PREFIX: &str = "Call probe_echo with value ";
/// The end of the echo line since 18.6.0 (GW-U-303); a released gateway's line ends at the nonce.
const ECHO_REPLY: &str = ", then reply with what it returned";
const LINES_PREFIX: &str =
    "Call probe_lines once. Set value to these two lines, with the line break between them:\n";
/// What the check hears after its tool's result, or instead of a call on a route without native tools.
const PASSED: &str = "The connectivity test passed.";

/// The answer to a route check request, or `None` for any other request.
pub(super) fn recognise(body: &Value) -> Option<Answer> {
    let tools = tool_names(body);
    let first = super::first_user_text(body);
    if tools == [LINES] {
        let value = first.strip_prefix(LINES_PREFIX)?;
        let (one, two) = value.split_once('\n')?;
        return (nonce(one) && one == two).then(|| Answer::Call {
            name: LINES,
            value: value.to_owned(),
        });
    }
    if !(tools.is_empty() || tools == [ECHO]) {
        return None;
    }
    if tools.is_empty() && first.starts_with(PICTURE_QUESTION) {
        let seen = media(body).and_then(|bytes| colours(&bytes));
        return Some(Answer::Text(seen.unwrap_or_else(|| NONE.to_owned())));
    }
    if tools.is_empty() && first.starts_with(SOUND_QUESTION) {
        let heard = media(body).and_then(|bytes| beeps(&bytes));
        return Some(Answer::Text(
            heard.map_or_else(|| NONE.to_owned(), |count| count.to_string()),
        ));
    }
    let line = first.strip_prefix(ECHO_PREFIX)?.strip_suffix('.')?;
    let value = line.strip_suffix(ECHO_REPLY).unwrap_or(line);
    if !nonce(value) {
        return None;
    }
    if tools.is_empty() || has_tool_result(body) {
        Some(Answer::Text(PASSED.to_owned()))
    } else {
        Some(Answer::Call {
            name: ECHO,
            value: value.to_owned(),
        })
    }
}

/// The first picture or sound in a request, whatever protocol carries it: a `data:` URL, or a part's `data`.
fn media(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::Object(fields) => fields.iter().find_map(|(key, field)| match field {
            Value::String(text) if key == "data" => STANDARD.decode(text).ok(),
            Value::String(text) if text.starts_with("data:") => {
                STANDARD.decode(text.split_once(";base64,")?.1).ok()
            }
            field => media(field),
        }),
        Value::Array(items) => items.iter().find_map(media),
        _ => None,
    }
}

/// The names of the two palette colours of the check's picture, a PNG whose palette follows its header.
fn colours(png: &[u8]) -> Option<String> {
    let palette = png.get(37..47)?.strip_prefix(b"PLTE")?;
    let names: Vec<&str> = palette
        .chunks(3)
        .map(
            |colour| match colour.iter().map(|part| *part > 100).collect::<Vec<_>>()[..] {
                [true, false, false] => "red",
                [false, true, false] => "green",
                [false, false, true] => "blue",
                [true, true, false] => "yellow",
                [true, true, true] => "white",
                _ => "black",
            },
        )
        .collect();
    Some(names.join(", "))
}

/// How often the check's 16-bit WAV goes from silence to sound.
fn beeps(wav: &[u8]) -> Option<usize> {
    let samples = wav.strip_prefix(b"RIFF")?.get(40..)?;
    let loud: Vec<bool> = samples.chunks(2).map(|sample| sample != [0, 0]).collect();
    let starts = loud.windows(2).filter(|pair| *pair == [false, true]);
    Some(starts.count())
}

/// The check's nonce: a short run of letters and digits (the gateway sends eight hex digits).
fn nonce(value: &str) -> bool {
    (1..=64).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// The offered tools' names on the Chat (`function.name`), Responses and Messages (`name`) wires.
fn tool_names(body: &Value) -> Vec<&str> {
    body["tools"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|tool| {
            tool["function"]["name"]
                .as_str()
                .or_else(|| tool["name"].as_str())
        })
        .collect()
}

/// Whether the history holds a tool's result: a Chat `tool` message, a Responses `function_call_output` item, or a
/// Messages `tool_result` part.
fn has_tool_result(body: &Value) -> bool {
    let items = body["messages"]
        .as_array()
        .or_else(|| body["input"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    items.iter().any(|item| {
        item["role"] == "tool"
            || item["type"] == "function_call_output"
            || item["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "tool_result"))
    })
}
