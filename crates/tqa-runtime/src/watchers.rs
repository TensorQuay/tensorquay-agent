//! Watchers (ADR-0042): commands the agent starts with `tqa-watch`, which the runtime runs past their command's end in a
//! process group the reaper spares, each line they print a wake of their own task. A watcher lives until it exits, the
//! agent or the person stops it, or the sandbox ends; the gateway turns its events into the task's messages and notices.
use crate::SupervisedGroups;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::mpsc;

/// How many watchers a task may run at once.
pub(crate) const MAX_WATCHERS: usize = 3;
/// The least time between two wakes of one watcher: what it prints meanwhile goes together in the next.
pub(crate) const WAKE_GAP: Duration = Duration::from_secs(10);
/// The most lines in one wake; the rest are counted, never sent.
pub(crate) const WAKE_LINES: usize = 20;
/// The most bytes of lines in one wake.
pub(crate) const WAKE_BYTES: usize = 4096;
/// The most bytes of one line; a longer one is cut.
pub(crate) const LINE_BYTES: usize = 1024;
/// How many of its last stderr lines a watcher's exit carries.
pub(crate) const LAST_LINES: usize = 20;

/// Where and how watchers run.
#[derive(Clone, Debug)]
pub(crate) struct WatcherSettings {
    /// The task's workspace: a watcher's working directory.
    pub workspace: PathBuf,
    /// Where each watcher's stderr is kept, as `<id>.log`.
    pub logs: PathBuf,
    /// [`WAKE_GAP`], shorter in tests.
    pub gap: Duration,
    /// [`MAX_WATCHERS`].
    pub max: usize,
}

/// Who stopped a watcher.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StoppedBy {
    /// The agent, with `tqa-watch --stop`.
    Agent,
    /// The person, with Stop watchers.
    Person,
    /// The sandbox or the runtime ended.
    SandboxEnd,
}

/// What a watcher did, for the gateway.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum WatcherEvent {
    /// It started, running `command`.
    Started { command: String },
    /// It printed `lines`, a wake of its task; `left_out` more lines went over a wake's bounds.
    Printed { lines: Vec<String>, left_out: u32 },
    /// It exited by itself with `status`; `last` are its last stderr lines.
    Exited { status: String, last: Vec<String> },
    /// It was stopped.
    Stopped { by: StoppedBy },
}

/// Why a watcher wasn't started or stopped.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum Refused {
    /// The task runs as many as it may.
    #[error("this task already runs {max} watchers; stop one first")]
    TooMany { max: usize },
    /// No running watcher has that id.
    #[error("no running watcher has that id")]
    NoSuchWatcher,
    /// The command couldn't be started.
    #[error("the watcher couldn't be started: {0}")]
    Spawn(String),
}

/// A running watcher, as `tqa-watch --list` shows it.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
    pub id: String,
    pub command: String,
    pub age: Duration,
    /// Its group's leader.
    pub pid: i32,
}

/// Prepares a watcher's command before it starts: the shell tool's environment in production.
pub(crate) type Prepare = Arc<dyn Fn(&mut tokio::process::Command) + Send + Sync>;

/// A task's watchers.
#[derive(Clone)]
pub(crate) struct Watchers {
    #[allow(dead_code)]
    settings: Arc<WatcherSettings>,
    #[allow(dead_code)]
    spared: SupervisedGroups,
    #[allow(dead_code)]
    events: mpsc::Sender<(String, WatcherEvent)>,
    #[allow(dead_code)]
    prepare: Prepare,
}

impl Watchers {
    pub(crate) fn new(
        settings: WatcherSettings,
        spared: SupervisedGroups,
        events: mpsc::Sender<(String, WatcherEvent)>,
        prepare: Prepare,
    ) -> Self {
        Self {
            settings: Arc::new(settings),
            spared,
            events,
            prepare,
        }
    }

    /// Starts `command` as a watcher; answers its id.
    ///
    /// # Errors
    /// [`Refused::TooMany`] at the bound, [`Refused::Spawn`] when it can't start.
    pub(crate) async fn start(&self, _command: &str) -> Result<String, Refused> {
        Err(Refused::Spawn("not built yet".into()))
    }

    /// Stops watcher `id` with its whole group.
    ///
    /// # Errors
    /// [`Refused::NoSuchWatcher`] when none runs with that id.
    pub(crate) async fn stop(&self, _id: &str, _by: StoppedBy) -> Result<(), Refused> {
        Err(Refused::NoSuchWatcher)
    }

    /// Stops every watcher.
    pub(crate) async fn stop_all(&self, _by: StoppedBy) {}

    /// The running watchers, oldest first.
    pub(crate) async fn list(&self) -> Vec<Listed> {
        Vec::new()
    }
}

#[cfg(test)]
#[path = "watchers_tests.rs"]
mod tests;
