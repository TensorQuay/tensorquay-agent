//! TOOL-U-182: what a task keeps under `.tqa/` is found by a search that names it, though the runtime's `.tqa/.gitignore` of `*`
//! (RT-I-065) keeps the folder out of git. A summary tells the agent to search its history file there; until 18.6.3 every
//! such search came back empty (found on 26 December 2026).
#[path = "support/context.rs"]
mod support;
use serde_json::{Value, json};
use std::{error::Error, fs, process::Command};
use tqa_testkit::{WorkspaceFixture, workspace_fixture};
use tqa_tools::{
    Tool, ToolError,
    builtin::{Glob, Grep},
};
type TestResult = Result<(), Box<dyn Error>>;

const HISTORY: &str = ".tqa/c1/history.md";
const SPILLED: &str = ".tqa/c1/spill/r1-1-a.txt";
const OTHER: &str = ".tqa/c2/history.md";

/// A workspace as the runtime leaves it, whose project ignores `ignored` itself.
fn workspace(ignored: &str) -> Result<WorkspaceFixture, Box<dyn Error>> {
    let fixture = workspace_fixture()?;
    let write = |path: &str, text: &str| -> std::io::Result<()> {
        let path = fixture.root().join(path);
        path.parent().map_or(Ok(()), fs::create_dir_all)?;
        fs::write(path, text)
    };
    write("main.md", "needle in the project\n")?;
    write(".tqa/.gitignore", "*\n")?;
    write(HISTORY, "# History\nneedle, 1,250 copies\n")?;
    write(SPILLED, "needle in a long result\n")?;
    write(OTHER, "needle of another task\n")?;
    write(".tqa/loose.md", "needle beside the tasks\n")?;
    // An ignore file further inside is someone's own and still holds; so does the rule about unnamed hidden folders.
    write(".tqa/c1/work/.gitignore", "built.md\n")?;
    write(".tqa/c1/work/built.md", "needle, built\n")?;
    write(".tqa/home/.cache/page.md", "needle, cached\n")?;
    if !ignored.is_empty() {
        write(".gitignore", ignored)?;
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

/// What the agent is told of a search that is refused.
async fn refused(
    tool: &dyn Tool,
    args: Value,
    fixture: &WorkspaceFixture,
) -> Result<String, Box<dyn Error>> {
    match tool.call(args.clone(), &support::context(fixture)).await {
        Err(ToolError::InvalidArgs { detail, .. }) => Ok(detail),
        other => Err(format!("{args}: {other:?}").into()),
    }
}

/// What the project itself ignores changes nothing: nothing, the folder, or everything.
const PROJECTS: [&str; 3] = ["", ".tqa/\n", "*\n"];

#[tokio::test]
async fn tool_u_182_grep_finds_what_is_named_under_the_private_folder() -> TestResult {
    for ignored in PROJECTS {
        let fixture = workspace(ignored)?;
        let root = fixture.root().to_str().ok_or("UTF-8")?.to_owned();
        let task = vec![HISTORY, SPILLED];
        for (path, glob, expected) in [
            (HISTORY.to_owned(), None, vec![HISTORY]),
            (HISTORY.to_owned(), Some("*.md"), vec![HISTORY]),
            (HISTORY.to_owned(), Some("*.txt"), vec![]),
            (SPILLED.to_owned(), None, vec![SPILLED]),
            (".tqa/c1".to_owned(), None, task.clone()),
            (".tqa/c1/".to_owned(), Some("*"), task.clone()),
            (".tqa/loose.md".to_owned(), None, vec![".tqa/loose.md"]),
            (".tqa/loose.md".to_owned(), Some("*.txt"), vec![]),
            (format!("./{HISTORY}"), None, vec![HISTORY]),
            (format!("{root}/{HISTORY}"), None, vec![HISTORY]),
            (format!("{root}/.tqa/c1"), None, task),
            (".".to_owned(), Some(".tqa/c1/*.md"), vec![HISTORY]),
        ] {
            let args = json!({"pattern": "needle", "path": path, "glob": glob});
            assert_eq!(
                found(&Grep::new(), args, &fixture).await?,
                expected,
                "{path} {glob:?}, the project ignores {ignored:?}"
            );
        }
        let args = json!({"pattern": "1,250", "path": HISTORY, "output_mode": "content"});
        assert_eq!(
            found(&Grep::new(), args, &fixture).await?,
            [format!("{HISTORY}:2:needle, 1,250 copies")]
        );
    }
    Ok(())
}

#[tokio::test]
async fn tool_u_182_glob_finds_what_is_named_under_the_private_folder() -> TestResult {
    for ignored in PROJECTS {
        let fixture = workspace(ignored)?;
        let root = fixture.root().to_str().ok_or("UTF-8")?.to_owned();
        for (pattern, expected) in [
            (HISTORY.to_owned(), vec![HISTORY]),
            (".tqa/c1/*".to_owned(), vec![HISTORY, SPILLED]),
            (".tqa/c1/**/*.md".to_owned(), vec![HISTORY]),
            (SPILLED.to_owned(), vec![SPILLED]),
            (format!("./{HISTORY}"), vec![HISTORY]),
            (format!("{root}/{HISTORY}"), vec![HISTORY]),
        ] {
            assert_eq!(
                found(&Glob::new(), json!({"pattern": pattern}), &fixture).await?,
                expected,
                "{pattern}, the project ignores {ignored:?}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn tool_u_182_a_search_that_does_not_name_the_folder_leaves_it_out() -> TestResult {
    let fixture = workspace("")?;
    let (grep, glob) = (Grep::new(), Glob::new());
    for args in [
        json!({"pattern": "needle"}),
        json!({"pattern": "needle", "path": "."}),
        json!({"pattern": "needle", "glob": "**/*.md"}),
        // Any hidden folder, or one of that name anywhere, doesn't say what in it is meant.
        json!({"pattern": "needle", "glob": ".*"}),
        json!({"pattern": "needle", "glob": "**/.*/**"}),
        json!({"pattern": "needle", "glob": "**/.tqa/**"}),
    ] {
        let rows = found(&grep, args.clone(), &fixture).await?;
        assert!(rows.iter().all(|row| row == "main.md"), "{args}: {rows:?}");
    }
    for pattern in ["**/*.md", "**/.*/**", "**/.tqa/**"] {
        let rows = found(&glob, json!({"pattern": pattern}), &fixture).await?;
        assert!(
            rows.iter().all(|row| !row.contains(".tqa/")),
            "{pattern}: {rows:?}"
        );
    }
    // Another folder whose name only begins so, or is written otherwise, is not the task's.
    fs::create_dir_all(fixture.root().join("sub/.tqa"))?;
    fs::write(fixture.root().join("sub/.tqa/x.md"), "needle\n")?;
    fs::write(fixture.root().join("sub/.gitignore"), ".tqa/\n")?;
    let args = json!({"pattern": "needle", "path": "sub/.tqa"});
    assert!(found(&grep, args, &fixture).await?.is_empty());
    let args = json!({"pattern": "needle", "path": ".TQA/c1/history.md"});
    assert!(grep.call(args, &support::context(&fixture)).await.is_err());
    // And git still leaves the folder out.
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(fixture.root())
            .output()
    };
    assert!(git(&["init", "-q"])?.status.success());
    assert!(git(&["add", "-A"])?.status.success());
    let staged = String::from_utf8(git(&["diff", "--cached", "--name-only"])?.stdout)?;
    assert!(
        !staged.lines().any(|path| path.starts_with(".tqa")),
        "{staged}"
    );
    Ok(())
}

/// The folder also holds other tasks' histories, people's digests and the shell's home: nobody searches all of it by accident.
/// An empty answer would read as "it was never said".
#[tokio::test]
async fn tool_u_182_the_folder_alone_is_refused_with_what_to_name_instead() -> TestResult {
    let fixture = workspace("")?;
    let root = fixture.root().to_str().ok_or("UTF-8")?.to_owned();
    let helps = |said: &str| {
        said.contains("name the file or folder inside .tqa, for example your history file")
    };
    for path in [".tqa", ".tqa/", "./.tqa", &format!("{root}/.tqa")] {
        for glob in [Value::Null, json!("*.md")] {
            let args = json!({"pattern": "needle", "path": path, "glob": glob});
            let said = refused(&Grep::new(), args, &fixture).await?;
            assert!(helps(&said), "{path}: {said}");
        }
    }
    for pattern in [
        ".tqa",
        ".tqa/",
        ".tqa/*",
        ".tqa/**",
        "./.tqa/**",
        ".tqa/*/history.md",
        ".tqa/{c1,c2}/history.md",
        ".tqa/c?/history.md",
        ".tqa/[a-c]1/history.md",
    ] {
        let said = refused(&Glob::new(), json!({"pattern": pattern}), &fixture).await?;
        assert!(helps(&said), "{pattern}: {said}");
        let args = json!({"pattern": "needle", "glob": pattern});
        let said = refused(&Grep::new(), args, &fixture).await?;
        assert!(helps(&said), "{pattern}: {said}");
    }
    Ok(())
}

/// `..` can't lead out of what is named: the path that it comes to counts.
#[tokio::test]
async fn tool_u_182_only_what_is_named_is_searched_and_nothing_beside_it() -> TestResult {
    let fixture = workspace("")?;
    for path in [
        ".tqa/c1",
        ".tqa/c1/spill",
        ".tqa/c1/history.md",
        ".tqa/home",
    ] {
        let args = json!({"pattern": "needle", "path": path});
        let rows = found(&Grep::new(), args, &fixture).await?;
        assert!(
            rows.iter().all(|row| row.starts_with(path)),
            "{path}: {rows:?}"
        );
    }
    for path in [".tqa/c1/..", ".tqa/c1/../c2/history.md"] {
        let args = json!({"pattern": "needle", "path": path});
        let output = Grep::new().call(args, &support::context(&fixture)).await;
        let rows = output.map(|output| output.text).unwrap_or_default();
        assert!(
            !rows.contains("c1") && !rows.contains("loose"),
            "{path}: {rows}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn tool_u_182_a_link_under_the_private_folder_is_never_followed() -> TestResult {
    let fixture = workspace("")?;
    let outside = tempfile::tempdir()?;
    fs::write(outside.path().join("secret.md"), "needle outside\n")?;
    let root = fixture.root();
    std::os::unix::fs::symlink(outside.path(), root.join(".tqa/link"))?;
    std::os::unix::fs::symlink(outside.path().join("secret.md"), root.join(".tqa/one.md"))?;
    std::os::unix::fs::symlink(outside.path(), root.join(".tqa/c1/link"))?;
    let args = json!({"pattern": "outside", "path": ".tqa/c1"});
    let rows = found(&Grep::new(), args, &fixture).await?;
    assert!(rows.is_empty(), "{rows:?}");
    for pattern in [
        ".tqa/c1/**/secret.md",
        ".tqa/link/*",
        ".tqa/link/secret.md",
        ".tqa/one.md",
    ] {
        let rows = found(&Glob::new(), json!({"pattern": pattern}), &fixture).await?;
        assert!(rows.is_empty(), "{pattern}: {rows:?}");
    }
    for path in [".tqa/link", ".tqa/link/secret.md", ".tqa/one.md"] {
        let args = json!({"pattern": "needle", "path": path});
        assert!(
            Grep::new()
                .call(args, &support::context(&fixture))
                .await
                .is_err(),
            "{path}"
        );
    }
    // Without the folder a pattern that names it finds nothing, and that is no fault.
    let empty = workspace_fixture()?;
    assert!(
        found(&Glob::new(), json!({"pattern": ".tqa/c1/*"}), &empty)
            .await?
            .is_empty()
    );
    Ok(())
}
