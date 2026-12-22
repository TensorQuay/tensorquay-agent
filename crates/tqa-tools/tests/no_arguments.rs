//! TOOL-U-172: a small model that calls a tool without arguments may invent one: `{"actor": "null"}` for a connector's
//! `actor_me`, refused three times, which ended the run (22 Dec 2026, three tries of three). Such a call can only mean
//! one thing, so it runs with none, a connector's tool too. A tool that declares an argument, or takes any, is left.
use serde_json::{Value, json};
use std::{error::Error, sync::Arc};
use tqa_tools::{Tool, ToolContext, ToolError, ToolName, ToolOutput, ToolRegistry, ToolSpec};

type TestResult = Result<(), Box<dyn Error>>;

const NAME: &str = "mcp.ledger.actor_me";

struct Remote(ToolSpec);
#[async_trait::async_trait]
impl Tool for Remote {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    async fn call(&self, _: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Err(ToolError::Cancelled)
    }
}

fn registry(parameters: Value) -> Result<ToolRegistry, Box<dyn Error>> {
    let mut registry = ToolRegistry::new();
    registry.register_mcp(Arc::new(Remote(ToolSpec {
        name: ToolName::mcp("ledger", "actor_me")?,
        description: "Who am I".into(),
        parameters,
        parallel_safe: true,
        changes_workspace: false,
    })))?;
    Ok(registry)
}

#[test]
fn tool_u_172_what_a_model_adds_to_a_tool_without_arguments_is_dropped() -> TestResult {
    for none in [
        json!({"type": "object", "properties": {}, "required": [], "additionalProperties": false}),
        json!({"type": "object", "additionalProperties": false}),
    ] {
        let registry = registry(none)?;
        for sent in [
            json!({"actor": "null"}),
            json!({"a": 1, "b": {"c": []}}),
            json!({}),
        ] {
            let mut args = sent.clone();
            registry.normalize_arguments(NAME, &mut args);
            assert_eq!(args, json!({}), "{sent}");
            registry.prepare(NAME, &args)?;
        }
    }
    Ok(())
}

#[test]
fn tool_u_172_a_tool_that_takes_arguments_keeps_what_was_sent() -> TestResult {
    // One declared argument: an unexpected one is still refused, by its name.
    let one = registry(json!({"type": "object", "additionalProperties": false,
        "properties": {"unit": {"type": "string"}}}))?;
    let mut args = json!({"actor": "null"});
    one.normalize_arguments(NAME, &mut args);
    assert_eq!(args, json!({"actor": "null"}));
    assert!(one.prepare(NAME, &args).is_err());
    // A schema that takes any argument, or names them by a pattern: the server's own business.
    for open in [
        json!({"type": "object"}),
        json!({"type": "object", "properties": {}, "additionalProperties": {"type": "string"}}),
        json!({"type": "object", "additionalProperties": false, "patternProperties": {"^x_": {}}}),
    ] {
        let registry = registry(open)?;
        let mut args = json!({"x_a": "1"});
        registry.normalize_arguments(NAME, &mut args);
        assert_eq!(args, json!({"x_a": "1"}));
        registry.prepare(NAME, &args)?;
    }
    Ok(())
}
