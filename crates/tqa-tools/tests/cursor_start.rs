//! TOOL-U-184: `"0"` and `""` as a cursor are the beginning, in every tool that pages. A small model sent `grep` the cursor
//! `"0"` with its first search and was refused (26 December 2026). Any other word that no tool gave stays refused.
#[path = "support/context.rs"]
mod support;
use serde_json::{Value, json};
use std::{error::Error, fmt::Write as _, fs, sync::Arc};
use tqa_testkit::{WorkspaceFixture, workspace_fixture};
use tqa_tools::{
    Tool, ToolRegistry,
    builtin::{Glob, Grep, ReadFile},
};
type TestResult = Result<(), Box<dyn Error>>;

/// Each paging tool with a call whose answer has more than one page.
fn calls() -> [(Arc<dyn Tool>, Value); 3] {
    [
        (Arc::new(ReadFile::new()), json!({"path": "long.txt"})),
        (
            Arc::new(Grep::new()),
            json!({"pattern": "entry", "path": "long.txt", "output_mode": "content", "max_results": 3}),
        ),
        (
            Arc::new(Glob::new()),
            json!({"pattern": "many/*", "max_results": 3}),
        ),
    ]
}

fn workspace() -> Result<WorkspaceFixture, Box<dyn Error>> {
    let fixture = workspace_fixture()?;
    let mut text = String::new();
    for line in 1..=300 {
        writeln!(text, "entry {line:03}")?;
    }
    fs::write(fixture.root().join("long.txt"), text)?;
    fs::create_dir(fixture.root().join("many"))?;
    for file in 1..=5 {
        fs::write(fixture.root().join(format!("many/{file}")), "x\n")?;
    }
    Ok(fixture)
}

fn with_cursor(args: &Value, cursor: &str) -> Value {
    let mut args = args.clone();
    args["cursor"] = json!(cursor);
    args
}

// TEST: TOOL-U-184
#[tokio::test]
async fn tool_u_184_zero_and_nothing_are_the_first_page_in_every_tool() -> TestResult {
    let fixture = workspace()?;
    let cx = support::context(&fixture);
    for (tool, args) in calls() {
        let name = tool.spec().name.as_str().to_owned();
        let first = tool.call(args.clone(), &cx).await?.text;
        assert!(first.contains("[partial: "), "{name} has more: {first}");
        for start in ["0", " 0 ", "", " "] {
            let page = tool.call(with_cursor(&args, start), &cx).await?.text;
            assert_eq!(page, first, "{name} with {start:?}");
        }
        for guess in ["1", "00", "0x0", "start"] {
            let refused = tool
                .call(with_cursor(&args, guess), &cx)
                .await
                .err()
                .ok_or("a guessed cursor was accepted")?;
            let said = refused.model_message();
            assert!(
                said.starts_with("invalid_args: /cursor: "),
                "{name} with {guess:?}: {said}"
            );
        }
    }
    Ok(())
}

// TEST: TOOL-U-184
/// Beside a line range too, and without the note about an ignored cursor (TOOL-U-051): nothing was ignored.
#[tokio::test]
async fn tool_u_184_zero_beside_a_line_range_reads_the_lines() -> TestResult {
    let fixture = workspace()?;
    let cx = support::context(&fixture);
    let args = json!({"path": "long.txt", "start_line": 5, "end_line": 7});
    let plain = ReadFile::new().call(args.clone(), &cx).await?.text;
    let zero = ReadFile::new()
        .call(with_cursor(&args, "0"), &cx)
        .await?
        .text;
    assert_eq!(zero, plain);
    Ok(())
}

// TEST: TOOL-U-184
/// The recorded call is the one that ran: the cursor is left out of it, as a null is (TOOL-U-034).
#[test]
fn tool_u_184_the_recorded_call_has_no_cursor() -> TestResult {
    let mut registry = ToolRegistry::new();
    for (tool, args) in calls() {
        let name = tool.spec().name.as_str().to_owned();
        registry.register(tool)?;
        let mut call = with_cursor(&args, "0");
        registry.normalize_arguments(&name, &mut call);
        assert_eq!(call, args, "{name}");
        let mut guess = with_cursor(&args, "1");
        registry.normalize_arguments(&name, &mut guess);
        assert_eq!(guess, with_cursor(&args, "1"), "{name}");
    }
    Ok(())
}
