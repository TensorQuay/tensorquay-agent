//! TOOL-U-175: when the system ends a command's program because the environment ran out of memory, the result says so,
//! with the limit and the way out. Found on 25 Dec 2026: a program that wrote 1 GiB in a 512 MiB environment was ended in
//! 6 of 15 tries, and the agent read only "Killed" and guessed. A line only when it is sure: never a wrong one.
#[path = "support/context.rs"]
mod support;
use serde_json::json;
use std::{error::Error, fs, path::Path};
use tqa_testkit::workspace_fixture;
use tqa_tools::{Tool, builtin::Shell};
type TestResult = Result<(), Box<dyn Error>>;

const LINE: &str = "the environment ran out of its memory";

/// The memory group's files as the kernel shows them, with `kills` so far.
fn group(directory: &Path, kills: u64, limit: &str) -> TestResult {
    let events =
        format!("low 0\nhigh 0\nmax 12\noom {kills}\noom_kill {kills}\noom_group_kill 0\n");
    fs::write(directory.join("memory.events"), events)?;
    fs::write(directory.join("memory.max"), format!("{limit}\n"))?;
    Ok(())
}

/// Runs `command` beside a group that has seen 3 kills; `$GROUP` is its folder. The text and the exit code.
async fn run(command: &str, limit: &str) -> Result<(String, Option<i32>), Box<dyn Error>> {
    let fixture = workspace_fixture()?;
    let cx = support::context(&fixture);
    let directory = tempfile::tempdir()?;
    group(directory.path(), 3, limit)?;
    let command = format!("GROUP='{}'; {command}", directory.path().display());
    let output = Shell::new()
        .with_memory_group(directory.path().to_owned())
        .call(json!({ "command": command }), &cx)
        .await?;
    Ok((output.text, output.exit_code))
}

/// One more kill in the group, as the kernel counts it.
const KILL: &str = "sed -i 's/^oom_kill 3$/oom_kill 4/' $GROUP/memory.events";

// TEST: TOOL-U-175
#[tokio::test]
async fn tool_u_175_a_program_ended_for_memory_says_why_and_what_helps() -> TestResult {
    // The command's own program; one the shell started, whose end the shell prints; one in a program's own words.
    for command in [
        format!("{KILL}; sh -c 'kill -9 $$'"),
        format!("{KILL}; sh -c 'kill -9 $$'; echo after"),
        format!("{KILL}; kill -9 $$"),
        format!(
            "{KILL}; echo 'process didn'\"'\"'t exit successfully (signal: 9, SIGKILL: kill)' >&2; exit 101"
        ),
    ] {
        let (text, _) = run(&command, "536870912").await?;
        assert_eq!(text.matches(LINE).count(), 1, "{command}: {text}");
        assert!(text.contains("ran out of its memory, 512 MiB."), "{text}");
        assert!(
            text.contains("parts of about 64 MB and sync each"),
            "{text}"
        );
        assert!(text.contains("Settings > Environments"), "{text}");
        assert!(text.ends_with(']'), "{text}");
    }
    // The limit is the group's own, and left out when it has none.
    let command = format!("{KILL}; sh -c 'kill -9 $$'");
    assert!(
        run(&command, "4294967296")
            .await?
            .0
            .contains("memory, 4 GiB.")
    );
    assert!(
        run(&command, "1610612736")
            .await?
            .0
            .contains("memory, 1536 MiB.")
    );
    let (text, _) = run(&command, "max").await?;
    assert!(text.contains("ran out of its memory."), "{text}");
    Ok(())
}

// TEST: TOOL-U-175
#[tokio::test]
async fn tool_u_175_there_is_no_line_that_could_be_wrong() -> TestResult {
    for (command, exit) in [
        // Nothing was killed: a program that ends so by itself, one killed by hand, and one that succeeds.
        ("exit 137".to_owned(), 137),
        ("sh -c 'kill -9 $$'".to_owned(), 137),
        ("echo fine".to_owned(), 0),
        // Something else in the environment was killed while this command ran.
        (format!("{KILL}; echo fine"), 0),
        (format!("{KILL}; echo wrong >&2; exit 1"), 1),
        // The counters are gone, or aren't what they were.
        (
            "rm $GROUP/memory.events; sh -c 'kill -9 $$'".to_owned(),
            137,
        ),
        (
            "echo 'oom_kill many' > $GROUP/memory.events; sh -c 'kill -9 $$'".to_owned(),
            137,
        ),
        (
            "echo 'oom_kill 0' > $GROUP/memory.events; sh -c 'kill -9 $$'".to_owned(),
            137,
        ),
    ] {
        let (text, code) = run(&command, "536870912").await?;
        assert!(!text.contains(LINE), "{command}: {text}");
        assert_eq!(code, Some(exit), "{command}");
    }
    // A microVM, or an engine without these counters: the folder has none.
    let fixture = workspace_fixture()?;
    let cx = support::context(&fixture);
    let empty = tempfile::tempdir()?;
    let output = Shell::new()
        .with_memory_group(empty.path().to_owned())
        .call(json!({"command": "sh -c 'kill -9 $$'"}), &cx)
        .await?;
    assert!(!output.text.contains(LINE), "{}", output.text);
    Ok(())
}
