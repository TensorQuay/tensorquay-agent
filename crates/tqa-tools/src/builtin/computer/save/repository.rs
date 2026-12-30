//! Where the workspace is a Git repository, the pictures the agent saves of its screen are left out of it: `git add -A`
//! would otherwise put the screen where the code goes, perhaps in public, and that can't be taken back (decided on
//! 25 Dec 2026). The line stands in `.git/info/exclude`, which is this copy's own and never committed.
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::Stdio,
    time::Duration,
};

use super::FOLDER;
use crate::{ToolContext, WorkspaceRoot, process_score::tool_command, repository::GIT_PATH};

/// The names the tool gives its pictures, and no other: a project's own `screenshots/` stays Git's.
const PATTERN: &str = "/screenshots/20[0-9][0-9]-[0-9][0-9]-[0-9][0-9]-[0-9][0-9][0-9][0-9]*.png";

/// How long Git may take to answer.
const ANSWER: Duration = Duration::from_secs(5);

/// What a saved picture is to the workspace's repository.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Repository {
    /// The workspace isn't one.
    None,
    /// It leaves the picture out.
    LeavesOut,
    /// It takes the picture in: a project's own `.gitignore` can say so, and Git reads that first.
    TakesIn,
    /// Git didn't say.
    Unknown,
}

/// Leaves the saved pictures out of the workspace's repository, if it is one, and says whether it is. `max` is the most
/// bytes an exclude file may have for the search tools to read it. Whether Git then leaves them out is Git's to say
/// ([`asked`]).
pub(super) fn leave_out(workspace: &WorkspaceRoot, max: usize) -> bool {
    let git = workspace.path().join(".git");
    match fs::symlink_metadata(&git) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        // A linked work tree's `.git` is a file that names a folder elsewhere, perhaps outside the workspace.
        Ok(metadata) if metadata.is_dir() => {}
        _ => return true,
    }
    // Behind a link the pictures have another path in the repository.
    let direct = workspace
        .resolve(FOLDER)
        .is_ok_and(|folder| folder == workspace.path().join(FOLDER));
    if direct && let Err(error) = exclude(&git.join("info"), max) {
        tracing::warn!(kind = ?error.kind(), "the saved screens can't be left out of the repository");
    }
    true
}

/// Whether the workspace's Git leaves `picture` out, as Git itself answers.
pub(super) async fn asked(cx: &ToolContext, picture: &str) -> Repository {
    let git = async {
        let mut command = tool_command("git", Some(OsStr::new(GIT_PATH)))?;
        command
            .args(["check-ignore", "--quiet", "--", picture])
            .current_dir(cx.workspace.path())
            .env_clear()
            .env("PATH", GIT_PATH)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            // Only the workspace's own repository, never one around it.
            .env("GIT_CEILING_DIRECTORIES", cx.workspace.path())
            .envs(crate::GIT_SAFETY_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command.status().await
    };
    match tokio::time::timeout(ANSWER, git).await {
        Ok(Ok(status)) => match status.code() {
            Some(0) => Repository::LeavesOut,
            Some(1) => Repository::TakesIn,
            _ => Repository::Unknown,
        },
        Ok(Err(error)) => {
            tracing::warn!(kind = ?error.kind(), "git couldn't be asked about a saved screen");
            Repository::Unknown
        }
        Err(_) => Repository::Unknown,
    }
}

/// Adds [`PATTERN`] to `exclude` in `info`, once; what stands there stays. A link is never followed, and a file the
/// search tools couldn't read afterwards isn't touched.
fn exclude(info: &Path, max: usize) -> io::Result<()> {
    match fs::create_dir(info) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        made => made?,
    }
    if !fs::symlink_metadata(info)?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let path = info.join("exclude");
    let known = match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Ok(metadata) if metadata.is_file() && metadata.len() <= max as u64 => {
            fs::read_to_string(&path)?
        }
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(error) => return Err(error),
    };
    if known.lines().any(|line| line == PATTERN) {
        return Ok(());
    }
    let start = if known.is_empty() || known.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let added = format!("{start}# Pictures the agent saved of its screen\n{PATTERN}\n");
    if known.len() + added.len() > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    OpenOptions::new()
        .append(true)
        .create(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(&path)?
        .write_all(added.as_bytes())
}
