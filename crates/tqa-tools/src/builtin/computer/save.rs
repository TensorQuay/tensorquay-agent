//! `save_screen` (18.7.0): the screen as a picture file of the workspace, for the agent to show the person. It is the
//! plain screen at its full size, never what the model was sent; it gets a name of its own and never replaces a file;
//! and its password fields are covered. Where a field is known and can't be covered for sure, nothing is saved.
mod repository;

use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};

use rustix::{
    fs::{CWD, RenameFlags, renameat_with},
    io::Errno,
};
use tokio_util::sync::CancellationToken;

use self::repository::Repository;
use super::{
    driver::{self, DriverError, Passwords, ScreenDriver},
    raster::Raster,
};
use crate::{
    ToolContext, ToolError, WorkspaceRoot,
    builtin::{atomic_write, file_io},
};

/// The workspace folder the pictures go to.
const FOLDER: &str = "screenshots";
/// The most pictures one run saves.
pub const MAX_SAVED: u32 = 50;
/// What stands where a password field was.
pub(super) const COVER: [u8; 3] = [96, 96, 96];
/// How many names one minute is tried for before giving up.
const MAX_NAMES: u32 = 1_000;
/// How often the screen is taken while it changes under the tool.
const MAX_LOOKS: u32 = 2;
/// How long the display gets to draw what the window has already said, before its pixels are read.
const DRAWN: Duration = Duration::from_millis(150);

/// Which minute it is where the task's person is.
pub trait LocalClock: Send + Sync {
    /// The local minute as a file is named by it, `2026-12-25-2104`; `None` when the time can't be read. It may block.
    fn minute(&self) -> Option<String>;
}

/// A saved screen.
pub(super) struct Saved {
    path: String,
    width: u32,
    height: u32,
    covered: usize,
    /// The window in front couldn't say what all its fields are.
    silent: bool,
    repository: Repository,
}

impl Saved {
    /// What the model reads: where the picture is, who can see it, and how to show it.
    pub(super) fn words(&self) -> String {
        let covered = match self.covered {
            0 => String::new(),
            1 => " 1 private field (a password, a code or a card's number) is covered in it."
                .to_owned(),
            count => format!(
                " {count} private fields (passwords, codes or card numbers) are covered in it."
            ),
        };
        let silent = match (self.silent, self.covered) {
            (false, _) => "",
            (true, 0) => {
                " This window doesn't say what its fields are, so nothing in it was covered. Look at the picture \
                 before you share it."
            }
            (true, _) => {
                " This window doesn't say what all its fields are, so others may not be covered. Look at the picture \
                 before you share it."
            }
        };
        let repository = match self.repository {
            Repository::None => "",
            Repository::LeavesOut => " It is left out of the Git repository.",
            Repository::TakesIn => " This Git repository takes pictures in: it may be committed.",
            Repository::Unknown => {
                " Whether the Git repository leaves it out isn't known: it may be committed."
            }
        };
        format!(
            "Saved the screen as {path} ({}×{}), a file in the workspace.{covered}{silent}{repository} To show \
             it to the person, put ![what it shows]({path}) on a line of its own in your answer.",
            self.width,
            self.height,
            path = self.path
        )
    }
}

/// The screen, and the password fields on it: read before the picture and after it, and the same both times, so a
/// cover never lies beside a field that moved meanwhile (TOOL-U-179).
async fn settled(
    driver: &dyn ScreenDriver,
    cx: &ToolContext,
) -> Result<(Raster, Passwords), Refused> {
    for _ in 0..MAX_LOOKS {
        let before = sure(driver).await?;
        cx.sleeper.sleep_named(DRAWN, "computer.drawn").await;
        cx.check()?;
        let raster = driver.screen().await.map_err(super::driver_error)?;
        let after = sure(driver).await?;
        if (&before.window, &before.fields) == (&after.window, &after.fields) {
            let silent = before.silent || after.silent;
            return Ok((raster, Passwords { silent, ..after }));
        }
    }
    Err(Unsure {
        why: "the screen changed while the picture was taken, so its private fields can't be covered for sure.",
        advice: "Wait until it stands still, then save the screen again.",
    }
    .into())
}

/// Where the password fields are, or the refusal when that isn't sure.
async fn sure(driver: &dyn ScreenDriver) -> Result<Passwords, Refused> {
    let found = driver
        .password_fields()
        .await
        .map_err(super::driver_error)?;
    let (why, advice) = match found.unsure {
        None => return Ok(found),
        Some(driver::Unsure::NoPlace) => (
            "a password or another private field is on the screen, and where exactly isn't known, so it can't be \
             covered.",
            "Close that window or panel, or go on past the sign-in, then save the screen again.",
        ),
        Some(driver::Unsure::Dialog) => (
            "the browser's page has a dialog open, and can't say where its password fields are until it is answered.",
            "Answer the dialog first, then save the screen again.",
        ),
        Some(driver::Unsure::Unanswered) => (
            "the window didn't answer where its password fields are.",
            "Wait a moment, then save the screen again.",
        ),
    };
    Err(Unsure { why, advice }.into())
}

/// How many refusals in a row the agent is asked to try again after; from the next on it goes on without the picture.
const TRIES: u32 = 2;

/// Why a screen can't be saved for now: nothing is written, and the agent can tell the person why.
pub(super) struct Unsure {
    why: &'static str,
    advice: &'static str,
}

impl Unsure {
    /// The refusal, the `refusals`th in a row (TOOL-U-191). Its code ends no run (CORE-E-066).
    pub(super) fn words(&self, refusals: u32) -> ToolError {
        let advice = if refusals <= TRIES {
            self.advice
        } else {
            "It was tried several times now. Go on without the picture, and tell the person that there is none and why."
        };
        ToolError::screen(
            "password_unsure",
            &format!("Nothing was saved: {} {advice}", self.why),
        )
    }
}

/// A saving that didn't happen.
pub(super) enum Refused {
    /// A private field on the screen can't be covered for sure now.
    Unsure(Unsure),
    /// Anything else.
    Tool(ToolError),
}

impl From<ToolError> for Refused {
    fn from(error: ToolError) -> Self {
        Self::Tool(error)
    }
}

impl From<Unsure> for Refused {
    fn from(unsure: Unsure) -> Self {
        Self::Unsure(unsure)
    }
}

/// Saves the screen as it is now.
///
/// # Errors
/// [`Refused::Unsure`] when a password field on the screen can't be covered for sure, and the driver's own when the
/// screen can't be read: a picture that might show one is never written. The workspace's own (full, a folder that isn't
/// one, a link out of it), and `Cancelled`.
pub(super) async fn screen(
    driver: &dyn ScreenDriver,
    clock: &Arc<dyn LocalClock>,
    cx: &ToolContext,
) -> Result<Saved, Refused> {
    cx.check()?;
    let (mut raster, passwords) = settled(driver, cx).await?;
    for field in &passwords.fields {
        raster.fill(*field, COVER);
    }
    let (width, height, covered) = (raster.width, raster.height, passwords.fields.len());
    let max_exclude = cx.limits.ignore_file_bytes;
    let (workspace, clock) = (cx.workspace.clone(), clock.clone());
    let (path, repository) = file_io::run(cx, move |cancel| {
        let minute = clock
            .minute()
            .ok_or_else(|| ToolError::Io("the time can't be read".into()))?;
        let png = raster.png();
        // Before the picture has its name: nothing that adds all files meanwhile takes it along.
        let repository = repository::leave_out(&workspace, max_exclude);
        let path = place(&workspace, &minute, cancel, |file| file.write_all(&png))?;
        Ok((path, repository))
    })
    .await?;
    // Git reads a project's own files before that line, so only Git knows (TOOL-U-193).
    let repository = if repository {
        repository::asked(cx, &path).await
    } else {
        Repository::None
    };
    Ok(Saved {
        path,
        width,
        height,
        covered,
        silent: passwords.silent,
        repository,
    })
}

/// Writes a picture under the first free name of `minute` and answers its path in the workspace. The whole file is
/// written beside its place first, so its name never stands for half a picture.
fn place(
    workspace: &WorkspaceRoot,
    minute: &str,
    cancel: &CancellationToken,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<String, ToolError> {
    file_io::cancelled(cancel)?;
    let folder = workspace.resolve(FOLDER)?;
    match fs::create_dir(&folder) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        made => made?,
    }
    if !folder.is_dir() {
        return Err(ToolError::PathInvalid(format!("{FOLDER} is not a folder")));
    }
    // Under a name that is left out of the repository as the picture's own is.
    let (mut file, temporary) = atomic_write::stage_as(&folder, minute, ".png")?;
    let placed = write(&mut file)
        .and_then(|()| file.sync_all())
        .map_err(ToolError::from)
        .and_then(|()| {
            file_io::cancelled(cancel)?;
            // The folder is still the one that was checked.
            if workspace.resolve(FOLDER)? != folder {
                return Err(ToolError::PathOutsideWorkspace);
            }
            name(&folder, &temporary, minute)
        });
    if placed.is_err()
        && let Err(error) = fs::remove_file(&temporary)
    {
        tracing::warn!(kind = ?error.kind(), "staging file cleanup failed");
    }
    placed.map(|name| format!("{FOLDER}/{name}"))
}

/// Gives the finished picture its name: the minute, or the minute and the next free number. It never replaces a file.
fn name(folder: &Path, temporary: &Path, minute: &str) -> Result<String, ToolError> {
    for number in 1..=MAX_NAMES {
        let name = if number == 1 {
            format!("{minute}.png")
        } else {
            format!("{minute}-{number}.png")
        };
        let place = folder.join(&name);
        let named = match renameat_with(CWD, temporary, CWD, &place, RenameFlags::NOREPLACE) {
            // A file system that doesn't know the flag (some network and user-space ones).
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => link_as(temporary, &place),
            renamed => renamed.map_err(io::Error::from),
        };
        match named {
            Ok(()) => return Ok(name),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    Err(ToolError::Io("no free name for the picture".into()))
}

/// Names a file by a second link, which never replaces one, and takes the first name away.
fn link_as(temporary: &Path, place: &Path) -> io::Result<()> {
    fs::hard_link(temporary, place)?;
    // The picture has its name; a staging name that stays is only untidy.
    if let Err(error) = fs::remove_file(temporary) {
        tracing::warn!(kind = ?error.kind(), "staging file cleanup failed");
    }
    Ok(())
}

/// The driver's answer when nothing says otherwise: the password fields among the focused window's elements. One of
/// them without a place on the screen leaves the answer unsure.
pub(super) async fn password_fields(
    driver: &(impl ScreenDriver + ?Sized),
) -> Result<Passwords, DriverError> {
    let snapshot = driver.marked_snapshot().await?;
    let places: Option<Vec<_>> = snapshot
        .elements
        .iter()
        .filter(|element| element.states.iter().any(|state| state == "password"))
        .map(|element| element.rect)
        .collect();
    Ok(Passwords {
        window: snapshot.window,
        unsure: places.is_none().then_some(driver::Unsure::NoPlace),
        fields: places.unwrap_or_default(),
        silent: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    // TEST: TOOL-U-177
    #[test]
    fn tool_u_177_a_full_workspace_says_so_and_keeps_no_half_picture() -> TestResult {
        let directory = tempfile::tempdir()?;
        let workspace = WorkspaceRoot::open(directory.path())?;
        let cancel = CancellationToken::new();
        let refused = place(&workspace, "2026-12-25-2104", &cancel, |file| {
            file.write_all(b"half")?;
            Err(io::ErrorKind::StorageFull.into())
        });
        assert_eq!(refused, Err(ToolError::WorkspaceFull));
        // Stopped after the bytes and before the name: no file either.
        let stopped = place(&workspace, "2026-12-25-2104", &cancel, |file| {
            file.write_all(b"whole")?;
            cancel.cancel();
            Ok(())
        });
        assert_eq!(stopped, Err(ToolError::Cancelled));
        assert_eq!(fs::read_dir(directory.path().join(FOLDER))?.count(), 0);
        Ok(())
    }

    // TEST: TOOL-U-193
    #[test]
    fn tool_u_193_an_unfinished_picture_is_left_out_as_the_finished_one() -> TestResult {
        let directory = tempfile::tempdir()?;
        let workspace = WorkspaceRoot::open(directory.path())?;
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(directory.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
        };
        assert!(git(&["init", "--quiet"])?.status.success());
        assert!(repository::leave_out(&workspace, 1 << 20));
        let cancel = CancellationToken::new();
        // Whoever adds all files while the picture is written: a watcher, the person's terminal.
        place(&workspace, "2026-12-25-2104", &cancel, |file| {
            file.write_all(b"half")?;
            let staged = fs::read_dir(directory.path().join(FOLDER))?.count();
            assert_eq!(staged, 1, "the unfinished picture stands there");
            assert!(git(&["add", "-A"])?.status.success());
            let taken = git(&["diff", "--cached", "--name-only"])?.stdout;
            assert_eq!(String::from_utf8_lossy(&taken), "");
            Ok(())
        })?;
        Ok(())
    }

    // TEST: TOOL-U-177
    #[test]
    fn tool_u_177_a_name_given_by_a_link_never_replaces_a_file() -> TestResult {
        let directory = tempfile::tempdir()?;
        let (staged, taken) = (directory.path().join("staged"), directory.path().join("a"));
        fs::write(&staged, b"picture")?;
        fs::write(&taken, b"the person's own")?;
        let refused = link_as(&staged, &taken).map_err(|error| error.kind());
        assert_eq!(refused, Err(io::ErrorKind::AlreadyExists));
        assert_eq!(fs::read(&taken)?, b"the person's own");
        let free = directory.path().join("b");
        link_as(&staged, &free)?;
        assert_eq!(fs::read(&free)?, b"picture");
        assert!(!staged.exists(), "one name is left");
        Ok(())
    }

    // TEST: TOOL-U-179
    #[test]
    fn tool_u_179_a_window_that_does_not_say_its_fields_is_saved_with_a_warning() {
        let words = |silent, covered| {
            Saved {
                path: "screenshots/2026-12-25-2104.png".into(),
                width: 400,
                height: 300,
                covered,
                silent,
                repository: Repository::None,
            }
            .words()
        };
        let warning = "Look at the picture before you share it.";
        let nothing = words(true, 0);
        assert!(
            nothing.contains(
                "This window doesn't say what its fields are, so nothing in it was covered. Look at the picture \
                 before you share it."
            ),
            "{nothing}"
        );
        let some = words(true, 1);
        assert!(some.contains("1 private field ("), "{some}");
        assert!(some.contains("others may not be covered"), "{some}");
        assert!(some.contains(warning), "{some}");
        assert!(!words(false, 1).contains(warning));
    }
}
