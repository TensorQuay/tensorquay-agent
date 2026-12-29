//! TOOL-U-185: on a shared workspace `.tqa/memory/tasks/` has a folder of finished tasks' digests for each person. A search
//! goes through one person's at a time, however it is written, and a search of the workspace through none.
#[path = "support/context.rs"]
mod support;
use serde_json::{Value, json};
use std::{error::Error, fs};
use tqa_testkit::{WorkspaceFixture, workspace_fixture};
use tqa_tools::{
    Tool, ToolError,
    builtin::{Glob, Grep},
};
type TestResult = Result<(), Box<dyn Error>>;

const MINE: &str = ".tqa/memory/tasks/0a-1/2026-12-01-t1.md";
const THEIRS: &str = ".tqa/memory/tasks/0b-2/2026-12-02-t2.md";
const HISTORY: &str = ".tqa/c1/history.md";
const DEEP: &str = ".tqa/c1/work/notes.md";

/// A shared workspace two people have finished tasks in; without the runtime's ignore file, which only git needs.
fn workspace() -> Result<WorkspaceFixture, Box<dyn Error>> {
    let fixture = workspace_fixture()?;
    for path in [
        MINE,
        THEIRS,
        HISTORY,
        DEEP,
        ".tqa/loose.md",
        "main.md",
        ".notes/n.md",
    ] {
        let path = fixture.root().join(path);
        path.parent().map_or(Ok(()), fs::create_dir_all)?;
        fs::write(path, "needle\n")?;
    }
    Ok(fixture)
}

/// What a search finds, or what the agent is told of one that is refused.
async fn asked(
    tool: &dyn Tool,
    args: Value,
    fixture: &WorkspaceFixture,
) -> Result<Result<Vec<String>, String>, Box<dyn Error>> {
    match tool.call(args, &support::context(fixture)).await {
        Ok(output) => {
            assert!(output.search.ok_or("metadata")?.complete);
            let rows = output.text.lines().filter(|line| !line.starts_with('['));
            Ok(Ok(rows.map(str::to_owned).collect()))
        }
        Err(ToolError::InvalidArgs { detail, .. }) => Ok(Err(detail)),
        Err(other) => Err(other.into()),
    }
}

/// The same pattern as `glob`'s own and as `grep`'s filter.
async fn both(pattern: &str, fixture: &WorkspaceFixture) -> Result<Vec<String>, Box<dyn Error>> {
    let globbed = asked(&Glob::new(), json!({"pattern": pattern}), fixture).await?;
    // The fixture's own repository is no part of this.
    let globbed = globbed.map(|rows| -> Vec<String> {
        rows.into_iter()
            .filter(|row| !row.starts_with(".git/"))
            .collect()
    });
    let args = json!({"pattern": "needle", "glob": pattern});
    assert_eq!(
        asked(&Grep::new(), args, fixture).await?,
        globbed,
        "{pattern}"
    );
    globbed.map_err(|said| format!("{pattern}: {said}").into())
}

#[tokio::test]
async fn tool_u_185_everyones_digests_together_are_refused() -> TestResult {
    let fixture = workspace()?;
    let root = fixture.root().to_str().ok_or("UTF-8")?.to_owned();
    let helps = |said: &str| said.contains("name one person's folder in .tqa/memory/tasks");
    for path in [
        ".tqa/memory",
        ".tqa/memory/",
        "./.tqa//memory/.",
        ".tqa/memory/tasks",
        ".tqa/memory/tasks/",
        ".tqa/memory/tasks/0a-1/..",
        &format!("{root}/.tqa/memory/tasks"),
    ] {
        let args = json!({"pattern": "needle", "path": path});
        let said = asked(&Grep::new(), args, &fixture).await?;
        assert!(
            said.as_ref().is_err_and(|said| helps(said)),
            "{path}: {said:?}"
        );
    }
    for pattern in [
        ".tqa/memory",
        ".tqa/memory/**",
        ".tqa/memory/tasks",
        ".tqa/memory/tasks/*",
        ".tqa/memory/tasks/**/*.md",
        ".tqa/memory/tasks/*/2026-12-02-t2.md",
        ".tqa/memory/tasks/0?-1/*",
        ".tqa/memory/t*/0b-2/*",
        ".tqa/./memory//tasks/**",
    ] {
        for (tool, args) in [
            (&Glob::new() as &dyn Tool, json!({"pattern": pattern})),
            (&Grep::new(), json!({"pattern": "needle", "glob": pattern})),
        ] {
            let said = asked(tool, args, &fixture).await?;
            assert!(
                said.as_ref().is_err_and(|said| helps(said)),
                "{pattern}: {said:?}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn tool_u_185_the_refusal_names_the_runs_own_persons_folder() -> TestResult {
    let fixture = workspace()?;
    let person = Some("0a-1".to_owned());
    let (glob, grep) = (
        Glob::new().for_person(person.clone()),
        Grep::new().for_person(person),
    );
    for (tool, args) in [
        (
            &glob as &dyn Tool,
            json!({"pattern": ".tqa/memory/tasks/**"}),
        ),
        (&grep, json!({"pattern": "needle", "path": ".tqa/memory"})),
        (
            &grep,
            json!({"pattern": "needle", "glob": ".tqa/memory/**"}),
        ),
    ] {
        let said = asked(tool, args.clone(), &fixture).await?;
        assert_eq!(
            said,
            Err(
                "name one person's folder in .tqa/memory/tasks, for example your own person's, \
                 .tqa/memory/tasks/0a-1"
                    .to_owned()
            ),
            "{args}"
        );
    }
    // Whose run it is only helps: another person's folder is as readable as with read_file.
    let args = json!({"pattern": "needle", "path": ".tqa/memory/tasks/0b-2"});
    assert_eq!(asked(&grep, args, &fixture).await??, [THEIRS]);
    // And it is the tool's word, not the model's.
    let args = json!({"pattern": "needle", "person": "0b-2"});
    assert!(asked(&grep, args, &fixture).await?.is_err());
    Ok(())
}

#[tokio::test]
async fn tool_u_185_one_persons_digests_are_searched() -> TestResult {
    let fixture = workspace()?;
    // The walk begins at the person's own folder: nothing above it says what in it is left out.
    for above in [".tqa", ".tqa/memory", ".tqa/memory/tasks"] {
        fs::write(fixture.root().join(above).join(".gitignore"), "*\n")?;
    }
    for path in [".tqa/memory/tasks/0a-1", ".tqa/memory/tasks/0a-1/", MINE] {
        let args = json!({"pattern": "needle", "path": path});
        let rows = asked(&Grep::new(), args, &fixture).await??;
        assert_eq!(rows, [MINE], "{path}");
    }
    for pattern in [
        ".tqa/memory/tasks/0a-1/*",
        ".tqa/memory/tasks/0a-1/**/*.md",
        MINE,
    ] {
        assert_eq!(both(pattern, &fixture).await?, [MINE], "{pattern}");
    }
    Ok(())
}

/// What is named may be written in more ways than one, and a folder alone means its files.
#[tokio::test]
async fn tool_u_185_other_spellings_find_the_same() -> TestResult {
    let fixture = workspace()?;
    let root = fixture.root().to_str().ok_or("UTF-8")?.to_owned();
    for (pattern, expected) in [
        (".tqa/c1", vec![HISTORY, DEEP]),
        (".tqa/c1/", vec![HISTORY, DEEP]),
        (".tqa/c1/work", vec![DEEP]),
        (".tqa/memory/tasks/0a-1", vec![MINE]),
        (".tqa/./c1/history.md", vec![HISTORY]),
        (".tqa//c1/*.md", vec![HISTORY, DEEP]),
        (".//.tqa/c1/./*.md", vec![HISTORY, DEEP]),
        (&format!("{root}//.tqa/c1/*.md"), vec![HISTORY, DEEP]),
        (".tqa/loose.md", vec![".tqa/loose.md"]),
        (".tqa/none", vec![]),
    ] {
        assert_eq!(both(pattern, &fixture).await?, expected, "{pattern}");
    }
    Ok(())
}

/// The folder is left out by the search itself: here no ignore file does it.
#[tokio::test]
async fn tool_u_185_a_search_of_the_workspace_never_goes_in() -> TestResult {
    let fixture = workspace()?;
    for (pattern, expected) in [
        (".*", vec![".notes/n.md"]),
        ("**/.*/**", vec![".notes/n.md"]),
        ("**/.tqa/**", vec![]),
        ("{.tqa,.notes}/**", vec![]),
        ("**/history.md", vec![]),
    ] {
        assert_eq!(both(pattern, &fixture).await?, expected, "{pattern}");
    }
    // One of the same name further in is the project's own.
    let own = "sub/.tqa/x.md";
    fs::create_dir_all(fixture.root().join("sub/.tqa"))?;
    fs::write(fixture.root().join(own), "needle\n")?;
    assert_eq!(both("sub/.tqa/*", &fixture).await?, [own]);
    Ok(())
}
