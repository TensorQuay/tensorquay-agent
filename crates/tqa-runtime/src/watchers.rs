//! Watchers (ADR-0042): commands the agent starts with `tqa-watch`, which the runtime runs past their command's end in a
//! process group the reaper spares, each line they print a wake of their own task. A watcher lives until it exits, the
//! agent or the person stops it, or the sandbox ends; the gateway turns its events into the task's messages and notices.
use crate::SupervisedGroups;
use rustix::process::{Pid, Signal, kill_process_group};
use std::{collections::VecDeque, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _},
    sync::{Mutex, mpsc, oneshot, watch},
    time::Instant,
};

/// How many watchers a task may run at once.
pub(crate) const MAX_WATCHERS: usize = tqa_types::MAX_WATCHERS;
/// The least time between two wakes of one watcher: what it prints meanwhile goes together in the next.
pub(crate) const WAKE_GAP: Duration = Duration::from_secs(10);
/// How long a wake waits after the first line that waits for it: a report of several lines comes in several pieces, a moment
/// apart, from a program whose every line leaves by itself (RT-I-156).
const SETTLE: Duration = Duration::from_millis(300);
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
    /// The session doesn't let watchers wake the task: an older gateway, or wakes turned off (review of #270, F4,
    /// F10).
    #[error(
        "watchers are off here: this installation doesn't let a watcher wake a task, so don't wait for one; check \
         again within this turn, or tell the person what you're waiting for"
    )]
    Off,
    /// It had already ended by itself, with this status, when the stop came: its exit wakes the task.
    #[error("it had already ended by itself ({0}); its end wakes the task")]
    Ended(String),
}

/// A running watcher, as `tqa-watch --list` shows it.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
    pub id: String,
    pub command: String,
    pub age: Duration,
    /// Its group's leader.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the watcher tests check the group a watcher runs in"
        )
    )]
    pub pid: i32,
}

/// Prepares a watcher's command before it starts: the shell tool's environment in production.
pub(crate) type Prepare = Arc<dyn Fn(&mut tokio::process::Command) + Send + Sync>;

/// How long a stopped watcher's group has after SIGTERM before SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(2);
/// How long an exited watcher's pipes are read for what it printed last.
const DRAIN: Duration = Duration::from_millis(300);
/// A watcher's log is started again past this size, so a chatty watcher can't fill the sandbox's `/tmp`.
const LOG_BYTES: u64 = 1024 * 1024;

struct Running {
    id: String,
    command: String,
    pid: i32,
    started: Instant,
    stop: Option<oneshot::Sender<StoppedBy>>,
    done: Option<tokio::task::JoinHandle<End>>,
}

#[derive(Default)]
struct State {
    next: u32,
    running: Vec<Running>,
}

/// A task's watchers.
#[derive(Clone)]
pub(crate) struct Watchers {
    settings: Arc<WatcherSettings>,
    spared: SupervisedGroups,
    events: mpsc::Sender<(String, WatcherEvent)>,
    prepare: Prepare,
    state: Arc<Mutex<State>>,
    /// Whether the session says watchers may wake the task (`session.config`'s `watchers`); off until it does.
    allowed: Arc<std::sync::atomic::AtomicBool>,
    /// Moves on whenever the list of running ones changed.
    changed: watch::Sender<u64>,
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
            state: Arc::default(),
            allowed: Arc::default(),
            changed: watch::Sender::default(),
        }
    }

    /// What the session says: whether watchers may wake the task. Watchers already running go on until they end or
    /// are stopped.
    pub(crate) fn allow(&self, on: bool) {
        self.allowed.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Starts `command` as a watcher; answers its id.
    ///
    /// # Errors
    /// [`Refused::Off`] unless the session lets watchers wake the task, [`Refused::TooMany`] at the bound,
    /// [`Refused::Spawn`] when it can't start.
    pub(crate) async fn start(&self, command: &str) -> Result<String, Refused> {
        if !self.allowed.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Refused::Off);
        }
        let mut state = self.state.lock().await;
        if state.running.len() >= self.settings.max {
            return Err(Refused::TooMany {
                max: self.settings.max,
            });
        }
        let spawn = |error: std::io::Error| Refused::Spawn(error.to_string());
        let id = format!("w{}", state.next + 1);
        tokio::fs::create_dir_all(&self.settings.logs)
            .await
            .map_err(spawn)?;
        let log = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .append(false)
            .open(self.log(&id))
            .await
            .map_err(spawn)?;
        // As the shell tool starts a command: the tool processes' OOM score, then the environment `prepare` gives.
        let mut process =
            tqa_tools::tool_command("sh", std::env::var_os("PATH").as_deref()).map_err(spawn)?;
        process.arg("-c").arg(command);
        (self.prepare)(&mut process);
        process
            .current_dir(&self.settings.workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        let child = process.spawn().map_err(spawn)?;
        let pid = child
            .id()
            .and_then(|pid| i32::try_from(pid).ok())
            .ok_or_else(|| Refused::Spawn("it exited at once".into()))?;
        self.spared.add(pid);
        state.next += 1;
        let _ = self
            .events
            .send((
                id.clone(),
                WatcherEvent::Started {
                    command: command.to_owned(),
                },
            ))
            .await;
        let (stop, stopped) = oneshot::channel();
        let done = tokio::spawn(
            Supervised {
                id: id.clone(),
                pid,
                child,
                stopped,
                log,
                gap: self.settings.gap,
                watchers: self.clone(),
            }
            .run(),
        );
        state.running.push(Running {
            id: id.clone(),
            command: command.to_owned(),
            pid,
            started: Instant::now(),
            stop: Some(stop),
            done: Some(done),
        });
        drop(state);
        self.changed.send_modify(|times| *times += 1);
        Ok(id)
    }

    /// Stops watcher `id` with its whole group; answers once it is gone and its event sent.
    ///
    /// # Errors
    /// [`Refused::NoSuchWatcher`] when none runs with that id; [`Refused::Ended`] when it had exited by itself before
    /// the stop was taken (its exit wakes the task).
    pub(crate) async fn stop(&self, id: &str, by: StoppedBy) -> Result<(), Refused> {
        let (stop, done) = {
            let mut state = self.state.lock().await;
            let running = state
                .running
                .iter_mut()
                .find(|running| running.id == id && running.stop.is_some())
                .ok_or(Refused::NoSuchWatcher)?;
            (running.stop.take(), running.done.take())
        };
        if let Some(stop) = stop {
            let _ = stop.send(by);
        }
        match done {
            Some(done) => match done.await {
                Ok(End::Exited(status)) => Err(Refused::Ended(status)),
                _ => Ok(()),
            },
            None => Ok(()),
        }
    }

    /// Stops every watcher; answers once all are gone.
    pub(crate) async fn stop_all(&self, by: StoppedBy) {
        let all: Vec<_> = {
            let mut state = self.state.lock().await;
            state
                .running
                .iter_mut()
                .map(|running| (running.stop.take(), running.done.take()))
                .collect()
        };
        let mut waits = Vec::new();
        for (stop, done) in all {
            if let Some(stop) = stop {
                let _ = stop.send(by);
            }
            waits.extend(done);
        }
        for done in waits {
            let _ = done.await;
        }
    }

    /// Where watcher `id`'s stderr is kept.
    pub(crate) fn log(&self, id: &str) -> PathBuf {
        self.settings.logs.join(format!("{id}.log"))
    }

    /// The running watchers, oldest first.
    pub(crate) async fn list(&self) -> Vec<Listed> {
        self.state
            .lock()
            .await
            .running
            .iter()
            .map(|running| Listed {
                id: running.id.clone(),
                command: running.command.clone(),
                age: running.started.elapsed(),
                pid: running.pid,
            })
            .collect()
    }

    /// A watcher ended: spared no longer, listed no longer.
    async fn forget(&self, id: &str, pid: i32) {
        self.spared.remove(pid);
        self.state
            .lock()
            .await
            .running
            .retain(|running| running.id != id);
        self.changed.send_modify(|times| *times += 1);
    }

    /// Hears of each change of the running watchers from now on; [`Self::list`] says which they are.
    pub(crate) fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }
}

/// How a watcher ended.
enum End {
    Exited(String),
    Stopped(StoppedBy),
}

/// One watcher's process, read and paced until it ends.
struct Supervised {
    id: String,
    pid: i32,
    child: tokio::process::Child,
    stopped: oneshot::Receiver<StoppedBy>,
    log: tokio::fs::File,
    gap: Duration,
    watchers: Watchers,
}

impl Supervised {
    /// Reads and paces the watcher until it ends; answers how.
    async fn run(mut self) -> End {
        let mut stdout = self.child.stdout.take();
        let mut stderr = self.child.stderr.take();
        let (mut out, mut err) = (Lines::default(), Lines::default());
        let mut pacer = Pacer::new(self.gap);
        let mut last: VecDeque<String> = VecDeque::with_capacity(LAST_LINES);
        let mut logged: u64 = 0;
        let (mut out_buffer, mut err_buffer) = ([0u8; 4096], [0u8; 4096]);
        let end = loop {
            let due = pacer.due_at();
            tokio::select! {
                by = &mut self.stopped => break End::Stopped(by.unwrap_or(StoppedBy::SandboxEnd)),
                status = self.child.wait() => {
                    break End::Exited(status.map_or_else(|_| "an unknown status".to_owned(), |status| status.to_string()));
                }
                read = read_some(stdout.as_mut(), &mut out_buffer), if stdout.is_some() => match read {
                    Some(bytes) => out.push(bytes).into_iter().for_each(|line| pacer.push(line)),
                    None => stdout = None,
                },
                read = read_some(stderr.as_mut(), &mut err_buffer), if stderr.is_some() => match read {
                    Some(bytes) => {
                        let lines = err.push(bytes);
                        self.logged(&lines, &mut logged, &mut last).await;
                    }
                    None => stderr = None,
                },
                () = sleep_until(due), if due.is_some() => {}
            }
            self.paced(&mut pacer, false).await;
        };
        match &end {
            End::Stopped(by) => {
                self.stop_group().await;
                self.send(WatcherEvent::Stopped { by: *by }).await;
            }
            End::Exited(status) => {
                // What it printed last is still in its pipes; a child it left behind goes with its group.
                let deadline = Instant::now() + DRAIN;
                while stdout.is_some() || stderr.is_some() {
                    tokio::select! {
                        read = read_some(stdout.as_mut(), &mut out_buffer), if stdout.is_some() => match read {
                            Some(bytes) => out.push(bytes).into_iter().for_each(|line| pacer.push(line)),
                            None => stdout = None,
                        },
                        read = read_some(stderr.as_mut(), &mut err_buffer), if stderr.is_some() => match read {
                            Some(bytes) => {
                                let lines = err.push(bytes);
                                self.logged(&lines, &mut logged, &mut last).await;
                            }
                            None => stderr = None,
                        },
                        () = tokio::time::sleep_until(deadline) => break,
                    }
                }
                out.rest().into_iter().for_each(|line| pacer.push(line));
                let rest: Vec<String> = err.rest().into_iter().collect();
                self.logged(&rest, &mut logged, &mut last).await;
                signal_group(self.pid, Signal::KILL);
                self.paced(&mut pacer, true).await;
                self.send(WatcherEvent::Exited {
                    status: status.clone(),
                    last: last.into_iter().collect(),
                })
                .await;
            }
        }
        self.watchers.forget(&self.id, self.pid).await;
        end
    }

    async fn send(&self, event: WatcherEvent) {
        let _ = self.watchers.events.send((self.id.clone(), event)).await;
    }

    /// Sends what is due, or everything waiting when `all`.
    async fn paced(&self, pacer: &mut Pacer, all: bool) {
        if let Some((lines, left_out)) = pacer.take(Instant::now(), all) {
            self.send(WatcherEvent::Printed { lines, left_out }).await;
        }
    }

    /// Keeps stderr lines in the log, started again past [`LOG_BYTES`], and the last [`LAST_LINES`].
    async fn logged(&mut self, lines: &[String], logged: &mut u64, last: &mut VecDeque<String>) {
        for line in lines {
            let size = u64::try_from(line.len() + 1).unwrap_or(u64::MAX);
            if *logged + size > LOG_BYTES && self.log.set_len(0).await.is_ok() {
                let _ = self.log.seek(std::io::SeekFrom::Start(0)).await;
                *logged = 0;
            }
            if self
                .log
                .write_all(format!("{line}\n").as_bytes())
                .await
                .is_ok()
            {
                *logged += size;
            }
            if last.len() == LAST_LINES {
                last.pop_front();
            }
            last.push_back(line.clone());
        }
        let _ = self.log.flush().await;
    }

    /// SIGTERM to the group, SIGKILL after [`STOP_GRACE`], the leader waited for.
    async fn stop_group(&mut self) {
        signal_group(self.pid, Signal::TERM);
        if tokio::time::timeout(STOP_GRACE, self.child.wait())
            .await
            .is_err()
        {
            signal_group(self.pid, Signal::KILL);
            let _ = self.child.wait().await;
        }
        signal_group(self.pid, Signal::KILL);
    }
}

fn signal_group(group: i32, signal: Signal) {
    if let Some(pid) = Pid::from_raw(group) {
        let _ = kill_process_group(pid, signal);
    }
}

/// Reads what a pipe has; `None` at its end or on a failure.
async fn read_some<'a, R: tokio::io::AsyncRead + Unpin>(
    pipe: Option<&mut R>,
    buffer: &'a mut [u8],
) -> Option<&'a [u8]> {
    let pipe = pipe?;
    match pipe.read(buffer).await {
        Ok(0) | Err(_) => None,
        Ok(read) => Some(&buffer[..read]),
    }
}

async fn sleep_until(due: Option<Instant>) {
    if let Some(due) = due {
        tokio::time::sleep_until(due).await;
    }
}

/// Splits a pipe's bytes into lines of at most [`LINE_BYTES`], never holding more than one line's worth.
#[derive(Default)]
struct Lines {
    current: Vec<u8>,
}

impl Lines {
    fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut done = Vec::new();
        for byte in bytes {
            if *byte == b'\n' {
                done.push(self.finish());
            } else if self.current.len() < LINE_BYTES {
                self.current.push(*byte);
            }
        }
        done
    }

    /// The last line, when it didn't end in a newline.
    fn rest(&mut self) -> Option<String> {
        (!self.current.is_empty()).then(|| self.finish())
    }

    fn finish(&mut self) -> String {
        let text = String::from_utf8_lossy(&self.current);
        let mut line = text.trim_end_matches('\r').to_owned();
        self.current.clear();
        // Invalid bytes become U+FFFD, three bytes each: cut again, at a character's boundary.
        if line.len() > LINE_BYTES {
            let mut end = LINE_BYTES;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            line.truncate(end);
        }
        line
    }
}

/// One watcher's wakes: each [`SETTLE`] after the first line that waits, one a gap at most, within [`WAKE_LINES`] and
/// [`WAKE_BYTES`].
struct Pacer {
    gap: Duration,
    last: Option<Instant>,
    /// When the first line that waits came; later ones don't put the wake off.
    since: Option<Instant>,
    waiting: Vec<String>,
    bytes: usize,
    left_out: u32,
}

impl Pacer {
    const fn new(gap: Duration) -> Self {
        Self {
            gap,
            last: None,
            since: None,
            waiting: Vec::new(),
            bytes: 0,
            left_out: 0,
        }
    }

    fn push(&mut self, line: String) {
        self.since.get_or_insert_with(Instant::now);
        if self.waiting.len() < WAKE_LINES && self.bytes + line.len() <= WAKE_BYTES {
            self.bytes += line.len();
            self.waiting.push(line);
        } else {
            self.left_out = self.left_out.saturating_add(1);
        }
    }

    /// When the next wake is due, if anything waits.
    fn due_at(&self) -> Option<Instant> {
        let settled = self.since? + SETTLE;
        Some(
            self.last
                .map_or(settled, |last| settled.max(last + self.gap)),
        )
    }

    /// The wake due at `now`, or anything waiting when `all`.
    fn take(&mut self, now: Instant, all: bool) -> Option<(Vec<String>, u32)> {
        let due = self.due_at()?;
        if !all && now < due {
            return None;
        }
        self.since = None;
        self.last = Some(now);
        self.bytes = 0;
        Some((
            std::mem::take(&mut self.waiting),
            std::mem::take(&mut self.left_out),
        ))
    }
}

#[cfg(test)]
#[path = "watchers_tests.rs"]
mod tests;
