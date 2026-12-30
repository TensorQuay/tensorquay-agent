//! What a `DOMSnapshot` says of a page's private fields (passwords, one-time codes, card numbers) and of its frames.
use std::collections::HashMap;

use serde_json::Value;

/// What a page calls such a field in its `autocomplete`, for a browser's password manager and its autofill.
const NAMED: [&str; 5] = [
    "current-password",
    "new-password",
    "one-time-code",
    "cc-csc",
    "cc-number",
];
/// The elements that hold a document of their own.
const HOLDERS: [&str; 5] = ["IFRAME", "FRAME", "EMBED", "OBJECT", "FENCEDFRAME"];

/// One document of a snapshot: the page's own, or that of a frame in the same process.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Document {
    /// Its frame's id.
    pub(super) frame: String,
    /// The document its frame stands in, and the frame's element there; none for the page's own.
    pub(super) holder: Option<(usize, i64)>,
    /// Its private fields that are laid out.
    pub(super) fields: Vec<i64>,
    /// Its laid-out elements whose document another process holds.
    pub(super) elsewhere: Vec<i64>,
}

/// The documents of a snapshot, in its order.
pub(super) fn documents(snapshot: &Value) -> Vec<Document> {
    let word = |index: &Value| {
        index
            .as_u64()
            .and_then(|index| snapshot["strings"].get(usize::try_from(index).ok()?))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let place = |value: &Value| {
        value
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(usize::MAX)
    };
    let mut holders = HashMap::new();
    let mut found = Vec::new();
    for (number, document) in list(&snapshot["documents"]).iter().enumerate() {
        let nodes = &document["nodes"];
        let ids = list(&nodes["backendNodeId"]);
        let inner = &nodes["contentDocumentIndex"];
        let inner: HashMap<usize, usize> = list(&inner["index"])
            .iter()
            .zip(&list(&inner["value"]))
            .map(|(node, held)| (place(node), place(held)))
            .collect();
        let mut this = Document {
            frame: word(&document["frameId"]).to_owned(),
            ..Document::default()
        };
        for node in list(&document["layout"]["nodeIndex"]).iter().map(place) {
            let Some(id) = ids.get(node).and_then(Value::as_i64) else {
                continue;
            };
            if let Some(held) = inner.get(&node) {
                holders.insert(*held, (number, id));
            } else if HOLDERS
                .contains(&word(&nodes["nodeName"][node]).to_ascii_uppercase().as_str())
            {
                this.elsewhere.push(id);
            }
            let attributes = list(&nodes["attributes"][node]);
            if !this.fields.contains(&id)
                && attributes
                    .chunks_exact(2)
                    .any(|pair| private(word(&pair[0]), word(&pair[1])))
            {
                this.fields.push(id);
            }
        }
        found.push(this);
    }
    for (number, document) in found.iter_mut().enumerate() {
        document.holder = holders.get(&number).copied();
    }
    found
}

/// Whether an attribute says that its field is one: a password input, or one its page names as a password, a code or a
/// card's number, which stays one while the page shows its text.
fn private(name: &str, value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    match name.to_ascii_lowercase().as_str() {
        "type" => value == "password",
        "autocomplete" => value
            .split_ascii_whitespace()
            .any(|token| NAMED.contains(&token)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Document, documents};

    // TEST: TOOL-U-178
    #[test]
    fn tool_u_178_a_pages_private_fields_are_found_by_what_they_are() {
        let strings = json!([
            "type",
            "PassWord",
            "text",
            "autocomplete",
            "section-a current-password",
            "new-password",
            "email",
            "value",
            "password",
            "one-time-code",
            "cc-csc",
            "billing cc-number",
            "cc-name"
        ]);
        let snapshot = json!({"strings": strings, "documents": [{
            "nodes": {
                "backendNodeId": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
                "attributes": [[], [0, 1], [0, 2, 3, 4], [3, 5], [0, 2, 3, 6], [0, 1], [0, 2, 7, 8], [3, 9], [3, 10],
                               [3, 11], [3, 12]],
            },
            "layout": {"nodeIndex": [1, 1, 2, 3, 4, 6, 7, 8, 9, 10]},
        }]});
        let found = documents(&snapshot);
        assert_eq!(
            found.first().map(|page| page.fields.clone()),
            Some(vec![2, 3, 4, 8, 9, 10]),
            "a password input, ones shown as text by their page, a code and a card's numbers; not an address, not one \
             that isn't laid out, not a field that only holds the word, not the name on a card"
        );
        assert!(documents(&json!({})).is_empty());
    }

    // TEST: TOOL-U-186
    #[test]
    fn tool_u_186_a_pages_frames_are_found_here_and_elsewhere() {
        let snapshot = json!({"strings": ["page", "inner", "IFRAME", "iframe", "DIV"], "documents": [
            {
                "frameId": 0,
                "nodes": {"backendNodeId": [1, 2, 3, 4, 5], "nodeName": [4, 2, 3, 4, 2],
                          "contentDocumentIndex": {"index": [1], "value": [1]}},
                "layout": {"nodeIndex": [0, 1, 2, 3]},
            },
            {"frameId": 1, "nodes": {"backendNodeId": [7], "nodeName": [2]}, "layout": {"nodeIndex": [0]}},
        ]});
        let page = Document {
            frame: "page".into(),
            elsewhere: vec![3],
            ..Document::default()
        };
        let inner = Document {
            frame: "inner".into(),
            holder: Some((0, 2)),
            elsewhere: vec![7],
            ..Document::default()
        };
        assert_eq!(documents(&snapshot), [page, inner]);
    }
}
