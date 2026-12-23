//! The gateway's naming call (tqa-gateway `relay/title.rs`), answered with the task's own first words when the scenario
//! says `"names_tasks": true` (TK-U-059). The scripted replies suit a task's turns, not its name: every task of an
//! installation with the test model was named after the script's first line. The call is known by offering no tools and
//! by how its instruction begins.
use super::scenario::Answer;
use serde_json::Value;

/// How the naming instruction begins, whatever language it asks for.
const INSTRUCTION: &str = "Name this task in 3 to 6 words, in ";
const WORDS: usize = 6;

/// The answer to a naming call, or `None` for any other request.
pub(super) fn recognise(body: &Value) -> Option<Answer> {
    let toolless = body["tools"].as_array().is_none_or(Vec::is_empty);
    if !toolless || !instruction(body).starts_with(INSTRUCTION) {
        return None;
    }
    let asked = super::first_user_text(body);
    let mut words = asked.split_whitespace();
    let kept: Vec<&str> = words.by_ref().take(WORDS).collect();
    let mut name = kept.join(" ");
    if words.next().is_some() {
        name = format!("{}…", name.trim_end_matches([',', '.', ':', ';']));
    }
    Some(Answer::Text(name))
}

/// The request's instruction: `instructions` or a system or developer item on the Responses wire, `system` on Messages,
/// the system message on Chat.
fn instruction(body: &Value) -> String {
    for whole in [&body["instructions"], &body["system"]] {
        if !whole.is_null() {
            return text(whole);
        }
    }
    let items = body["messages"]
        .as_array()
        .or_else(|| body["input"].as_array());
    items
        .into_iter()
        .flatten()
        .find(|item| item["role"] == "system" || item["role"] == "developer")
        .map_or_else(String::new, |item| text(&item["content"]))
}

/// A string, or the text of its parts.
fn text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
