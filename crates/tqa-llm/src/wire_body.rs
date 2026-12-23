//! A request body's bytes, with each tool named before it is described (LLM-U-060). `serde_json` writes an object's keys
//! sorted, so a tool went out as `description`, `name`, `type`. A server that pastes the tool's text into the prompt as
//! it came then shows the model a description and, after it, whose it is; some models took it for the next tool's.
use serde::ser::{Serialize, SerializeMap as _, Serializer};
use serde_json::Value;

/// What a tool begins with, in this order; its other keys follow as `serde_json` has them.
const FIRST: [&str; 3] = ["type", "name", "description"];

/// Writes `body`, whichever protocol it is of, as it goes to the model's server.
///
/// # Errors
/// As [`serde_json::to_vec`], for a value that can't be written.
pub fn encode_body(body: &Value) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(&Body(body))
}

struct Body<'a>(&'a Value);

impl Serialize for Body<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Value::Object(body) = self.0 else {
            return self.0.serialize(serializer);
        };
        let mut map = serializer.serialize_map(Some(body.len()))?;
        for (key, value) in body {
            match value {
                Value::Array(tools) if key == "tools" => {
                    let tools: Vec<_> = tools.iter().map(Tool).collect();
                    map.serialize_entry(key, &tools)?;
                }
                _ => map.serialize_entry(key, value)?,
            }
        }
        map.end()
    }
}

/// A tool, or the `function` a Chat tool holds.
struct Tool<'a>(&'a Value);

impl Serialize for Tool<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Value::Object(tool) = self.0 else {
            return self.0.serialize(serializer);
        };
        let mut map = serializer.serialize_map(Some(tool.len()))?;
        for key in FIRST {
            if let Some(value) = tool.get(key) {
                map.serialize_entry(key, value)?;
            }
        }
        for (key, value) in tool {
            if FIRST.contains(&key.as_str()) {
                continue;
            }
            if key == "function" {
                map.serialize_entry(key, &Tool(value))?;
            } else {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    // TEST: LLM-U-060
    #[test]
    fn llm_u_060_nothing_but_the_order_of_a_tools_keys_changes() -> TestResult {
        for (body, tools) in [
            (
                json!({"a": 1, "tools": [{"type": "function", "zz": 2, "aa": 1, "function": {"name": "n", "description": "d", "parameters": {"name": 1, "description": 2}}}], "z": 1}),
                r#""tools":[{"type":"function","aa":1,"function":{"name":"n","description":"d","parameters":{"description":2,"name":1}},"zz":2}]"#,
            ),
            // A tool of the server's own has no description; a list entry may be no object at all.
            (
                json!({"tools": [{"type": "web_search_20250305", "name": "web_search", "max_uses": 5}, "odd", null]}),
                r#""tools":[{"type":"web_search_20250305","name":"web_search","max_uses":5},"odd",null]"#,
            ),
            // `tools` that isn't a list stays as it is.
            (
                json!({"tools": {"name": "n", "description": "d"}}),
                r#""tools":{"description":"d","name":"n"}"#,
            ),
        ] {
            let sent = encode_body(&body)?;
            let text = String::from_utf8(sent.clone())?;
            assert!(text.contains(tools), "{text}");
            assert_eq!(serde_json::from_slice::<Value>(&sent)?, body);
            assert_eq!(
                sent.len(),
                serde_json::to_vec(&body)?.len(),
                "the size limits hold as before"
            );
        }
        for body in [
            json!({"messages": [{"role": "user", "name": "n", "description": "d"}]}),
            json!([1]),
            json!("text"),
        ] {
            assert_eq!(encode_body(&body)?, serde_json::to_vec(&body)?);
        }
        Ok(())
    }
}
