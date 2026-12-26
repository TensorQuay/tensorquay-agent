//! TOOL-U-183: a glob without a slash is a file's name: `grep` and `glob` find it at any depth, as ripgrep does. Until 18.7.0
//! `alpha.rs` meant the workspace's top folder only, so `path: "src"` with `glob: "alpha.rs"`, or a task's folder with
//! `history.md`, came back empty and complete, and the agent took it that nothing was there (26 December 2026).
#[path = "support/context.rs"]
mod support;
use serde_json::{Value, json};
use std::{error::Error, fs};
use tqa_testkit::{WorkspaceFixture, workspace_fixture};
use tqa_tools::{
    Tool,
    builtin::{Glob, Grep},
};
type TestResult = Result<(), Box<dyn Error>>;

const TOP: &str = "alpha.rs";
const INNER: &str = "src/alpha.rs";
const DEEP: &str = "src/deep/alpha.rs";
const BETA: &str = "src/deep/beta.rs";
const HISTORY: &str = ".tqa/c1/history.md";

fn workspace() -> Result<WorkspaceFixture, Box<dyn Error>> {
    let fixture = workspace_fixture()?;
    for (path, text) in [
        (TOP, "needle"),
        (INNER, "needle"),
        (DEEP, "needle"),
        (BETA, "needle"),
        // Names that only begin or end so, and a folder of that name.
        ("src/alpha.rs.bak", "needle"),
        ("src/old_alpha.rs", "needle"),
        ("other/alpha.rs/note.md", "needle"),
        ("src/.hidden.rs", "needle"),
        ("src/.cache/alpha.rs", "needle"),
        (".gitignore", "built/"),
        ("built/alpha.rs", "needle"),
        (".tqa/.gitignore", "*"),
        (HISTORY, "needle"),
        (".tqa/c1/spill/r1.txt", "needle"),
        (".tqa/c2/history.md", "needle"),
    ] {
        let path = fixture.root().join(path);
        path.parent().map_or(Ok(()), fs::create_dir_all)?;
        fs::write(path, format!("{text}\n"))?;
    }
    Ok(fixture)
}

async fn found(
    tool: &dyn Tool,
    args: Value,
    fixture: &WorkspaceFixture,
) -> Result<Vec<String>, Box<dyn Error>> {
    let output = tool.call(args, &support::context(fixture)).await?;
    assert!(output.search.ok_or("metadata")?.complete);
    // A notice about the fixture's binary file is no row.
    let rows = output.text.lines().filter(|line| !line.starts_with('['));
    Ok(rows.map(str::to_owned).collect())
}

// TEST: TOOL-U-183
#[tokio::test]
async fn tool_u_183_grep_finds_a_named_file_below_the_path() -> TestResult {
    let fixture = workspace()?;
    for (path, glob, expected) in [
        ("src", "alpha.rs", vec![INNER, DEEP]),
        ("src/deep", "alpha.rs", vec![DEEP]),
        ("src/deep/alpha.rs", "alpha.rs", vec![DEEP]),
        ("src/deep/alpha.rs", "beta.rs", vec![]),
        (".tqa/c1", "history.md", vec![HISTORY]),
        (HISTORY, "history.md", vec![HISTORY]),
        ("src", "{alpha,beta}.rs", vec![INNER, DEEP, BETA]),
        ("src", "alph?.r[s]", vec![INNER, DEEP]),
    ] {
        let args = json!({"pattern": "needle", "path": path, "glob": glob});
        assert_eq!(
            found(&Grep::new(), args, &fixture).await?,
            expected,
            "{path} {glob}"
        );
    }
    Ok(())
}

// TEST: TOOL-U-183
/// Over the whole workspace; what is ignored or hidden, and the tasks' own folder, stay out as before.
#[tokio::test]
async fn tool_u_183_a_name_is_found_anywhere_but_in_what_is_left_out() -> TestResult {
    let fixture = workspace()?;
    for (name, expected) in [
        // A folder of that name (other/alpha.rs/) is no file of that name.
        ("alpha.rs", vec![TOP, INNER, DEEP]),
        ("beta.rs", vec![BETA]),
        ("history.md", vec![]),
        // A name with a dot of its own asks for the hidden file, not for hidden folders.
        (".hidden.rs", vec!["src/.hidden.rs"]),
    ] {
        assert_eq!(
            found(&Glob::new(), json!({"pattern": name}), &fixture).await?,
            expected,
            "glob {name}"
        );
        let args = json!({"pattern": "needle", "glob": name});
        assert_eq!(
            found(&Grep::new(), args, &fixture).await?,
            expected,
            "grep {name}"
        );
    }
    Ok(())
}

// TEST: TOOL-U-183
/// A glob with a slash still holds for the whole path from the workspace, and one without still finds all it found.
#[tokio::test]
async fn tool_u_183_a_glob_with_a_slash_is_as_it_was() -> TestResult {
    let fixture = workspace()?;
    let src = vec![INNER, "src/alpha.rs.bak", DEEP, BETA, "src/old_alpha.rs"];
    for (pattern, expected) in [
        ("src/alpha.rs", vec![INNER]),
        ("deep/alpha.rs", vec![]),
        ("src/deep/*.rs", vec![DEEP, BETA]),
        ("**/beta.rs", vec![BETA]),
        ("src/**/alpha.rs", vec![INNER, DEEP]),
        (HISTORY, vec![HISTORY]),
        // No slash: the beginning of a path, as today.
        ("src*", src),
    ] {
        assert_eq!(
            found(&Glob::new(), json!({"pattern": pattern}), &fixture).await?,
            expected,
            "{pattern}"
        );
    }
    let args = json!({"pattern": "needle", "path": "src", "glob": "deep/alpha.rs"});
    assert!(found(&Grep::new(), args, &fixture).await?.is_empty());
    Ok(())
}
