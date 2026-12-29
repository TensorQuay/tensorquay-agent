//! Specific-PID reaping never consumes a child owned by the asynchronous process driver.
use super::SupervisedGroups;
use crate::{RuntimeError, RuntimeLimits};
use rustix::{
    io::Errno,
    process::{self, Pid, Signal, WaitOptions},
};
use std::{
    collections::HashMap,
    io::Read as _,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio::sync::oneshot;
use tqa_types::{Clock, Sleeper};

const POLL_INTERVAL: Duration = Duration::from_millis(10);
const STAT_BYTES: u64 = 4096;
/// In a desktop session, how long an orphan has to become the display's client before it is reaped (ADR-0039 section
/// 10): an application a call starts in the background may connect only after the call has ended.
pub(super) const GRACE: Duration = Duration::from_secs(10);

/// A direct child, and when it started (`/proc/<pid>/stat`'s starttime, in clock ticks since boot): a pid looked at
/// again later is the same process only if it started at the same time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Child {
    pub(super) pid: Pid,
    pub(super) start: u64,
}

/// One pass: whether nothing was left to kill, and the young orphans it left to decide later.
struct Pass {
    done: bool,
    deferred: Vec<Child>,
}
type Job = Box<dyn FnOnce() + Send>;

/// The clean-up's own thread, there from the start (RT-I-126): at the environment's process limit no other can be
/// started, and work given to the runtime's pool would wait for as long as the limit holds. It ends with the last
/// handle.
#[derive(Clone)]
pub(super) struct Hand {
    jobs: mpsc::Sender<Job>,
}
impl Hand {
    pub(super) fn start() -> Result<Self, RuntimeError> {
        let (jobs, waiting) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("tqa-cleanup".into())
            .spawn(move || waiting.into_iter().for_each(|job| job()))
            .map_err(|_| RuntimeError::io("cleanup thread"))?;
        Ok(Self { jobs })
    }
    /// Does `work` once the work before it is done. Work whose answer nobody waits for any more is never begun: late, it
    /// could end what a newer call has just started. Work that panics gives no answer, and the thread goes on.
    pub(super) fn does<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (answer, answered) = oneshot::channel();
        let job: Job = Box::new(move || {
            if answer.is_closed() {
                return;
            }
            if let Ok(done) = catch_unwind(AssertUnwindSafe(work)) {
                // Nobody waits any more: what was begun is done all the same.
                let _ = answer.send(done);
            }
        });
        // Not taken only when the thread is gone: the job goes with its answer, which the caller hears.
        let _ = self.jobs.send(job);
        answered
    }
}

pub(super) struct Reaper {
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
    limits: RuntimeLimits,
    hand: Hand,
    pub(super) supervised: SupervisedGroups,
}
impl Reaper {
    pub fn new(
        clock: Arc<dyn Clock>,
        sleeper: Arc<dyn Sleeper>,
        limits: RuntimeLimits,
    ) -> Result<Self, RuntimeError> {
        process::set_child_subreaper(Some(Pid::INIT))
            .map_err(|_| RuntimeError::io("child subreaper"))?;
        Ok(Self {
            clock,
            sleeper,
            limits,
            hand: Hand::start()?,
            supervised: SupervisedGroups::default(),
        })
    }
    pub async fn reap(&self) -> Result<(), RuntimeError> {
        let started = self.clock.now();
        let mut deferred: Vec<Child> = Vec::new();
        loop {
            let limit = self.limits.max_children;
            let supervised = self.supervised.clone();
            let mut pass = self.hand.does(move || reap_pass(limit, &supervised));
            let remaining = self
                .limits
                .reap_timeout
                .saturating_sub(self.clock.now().saturating_duration_since(started));
            let result = tokio::select! {biased;
                result=&mut pass=>result.map_err(|_|RuntimeError::Worker)?,
                ()=self.sleeper.sleep(remaining)=>return Err(RuntimeError::Timeout),
            }?;
            let fresh: Vec<Child> = result
                .deferred
                .into_iter()
                .filter(|child| !deferred.contains(child))
                .collect();
            deferred.extend(fresh);
            if result.done {
                self.decide_later(deferred);
                return Ok(());
            }
            if self.clock.now().saturating_duration_since(started) >= self.limits.reap_timeout {
                return Err(RuntimeError::Timeout);
            }
            self.sleeper.sleep(POLL_INTERVAL.min(remaining)).await;
        }
    }
}
impl Reaper {
    /// Once [`GRACE`] has passed, the young orphans a reap left: each still the runtime's child (the same process, by
    /// its start) and still not the display's client is killed; one that became a client stays. Only these pids are
    /// looked at, never every child, so a shell call in flight meanwhile is untouched.
    fn decide_later(&self, deferred: Vec<Child>) {
        if deferred.is_empty() {
            return;
        }
        let sleeper = self.sleeper.clone();
        let supervised = self.supervised.clone();
        let limit = self.limits.max_children;
        let hand = self.hand.clone();
        tokio::spawn(async move {
            sleeper.sleep(GRACE).await;
            let decided = hand
                .does(move || decide(&deferred, &supervised, limit))
                .await;
            if !matches!(decided, Ok(Ok(()))) {
                tracing::warn!("the young orphans' later reap failed");
            }
        });
    }
}

fn reap_pass(limit: usize, supervised: &SupervisedGroups) -> Result<Pass, RuntimeError> {
    // A recorded MCP server's, watcher's or the browser's leader and its group's members (an orphan of theirs included)
    // are left alone, and in a desktop session so are
    // the display's clients (an application the agent opened) and, until a later decision, orphans too young to have
    // become one; every other direct child is killed with its group.
    let mut children: Vec<Child> = children(limit)?
        .into_iter()
        .filter(|child| !spared(supervised, child.pid))
        .collect();
    let mut deferred = Vec::new();
    if let Some(display) = supervised.display()
        && !children.is_empty()
    {
        let clients = super::display::clients(&display, limit);
        children.retain(|child| !super::display::holds(child.pid.as_raw_nonzero().get(), &clients));
        let now = uptime()?;
        (deferred, children) = children
            .into_iter()
            .partition(|child| young(child.start, now));
    }
    for child in &children {
        kill(child.pid)?;
    }
    Ok(Pass {
        done: children.is_empty(),
        deferred,
    })
}

/// The deferred orphans that are still the runtime's children, the same processes, and still not the display's
/// clients, are killed.
fn decide(
    deferred: &[Child],
    supervised: &SupervisedGroups,
    limit: usize,
) -> Result<(), RuntimeError> {
    let now: HashMap<Pid, u64> = children(limit)?
        .into_iter()
        .map(|child| (child.pid, child.start))
        .collect();
    let clients = supervised
        .display()
        .map(|display| super::display::clients(&display, limit))
        .unwrap_or_default();
    for child in deferred {
        let same = now.get(&child.pid) == Some(&child.start);
        let raw = child.pid.as_raw_nonzero().get();
        if same && !spared(supervised, child.pid) && !super::display::holds(raw, &clients) {
            kill(child.pid)?;
        }
    }
    Ok(())
}

/// Whether the reaper leaves direct child `pid` alone: a recorded leader or a member of its group.
fn spared(supervised: &SupervisedGroups, pid: Pid) -> bool {
    let group = process::getpgid(Some(pid))
        .ok()
        .map(|group| group.as_raw_nonzero().get());
    supervised.spares(pid.as_raw_nonzero().get(), group)
}

/// Kills a child with its group (when it has one of its own) and reaps it.
fn kill(pid: Pid) -> Result<(), RuntimeError> {
    match process::getpgid(Some(pid)) {
        Ok(group) if group != process::getpgrp() => {
            ignore_gone(process::kill_process_group(group, Signal::KILL))?;
        }
        Ok(_) => {}
        Err(Errno::SRCH) => return Ok(()),
        Err(_) => return Err(RuntimeError::io("process group lookup")),
    }
    ignore_gone(process::kill_process(pid, Signal::KILL))?;
    match process::waitpid(Some(pid), WaitOptions::NOHANG) {
        Ok(_) | Err(Errno::CHILD) => Ok(()),
        Err(_) => Err(RuntimeError::io("process reap")),
    }
}

/// Whether a process that started at `start` is younger than [`GRACE`] at `now` (both in clock ticks since boot).
pub(super) fn young(start: u64, now: u64) -> bool {
    let ticks = rustix::param::clock_ticks_per_second();
    now.saturating_sub(start) < GRACE.as_secs().saturating_mul(ticks)
}

/// Clock ticks since boot, from `/proc/uptime`.
fn uptime() -> Result<u64, RuntimeError> {
    let text =
        std::fs::read_to_string("/proc/uptime").map_err(|_| RuntimeError::io("uptime read"))?;
    uptime_ticks(&text, rustix::param::clock_ticks_per_second())
        .ok_or(RuntimeError::io("uptime parse"))
}

/// `/proc/uptime`'s first field (`<seconds>.<hundredths>`) in clock ticks, without floating point.
pub(super) fn uptime_ticks(text: &str, ticks: u64) -> Option<u64> {
    let (seconds, hundredths) = text.split_whitespace().next()?.split_once('.')?;
    let seconds: u64 = seconds.parse().ok()?;
    let hundredths: u64 = hundredths.get(..2)?.parse().ok()?;
    Some(seconds.checked_mul(ticks)? + hundredths * ticks / 100)
}
fn ignore_gone(result: Result<(), Errno>) -> Result<(), RuntimeError> {
    match result {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(_) => Err(RuntimeError::io("process signal")),
    }
}
fn children(limit: usize) -> Result<Vec<Child>, RuntimeError> {
    let entries = std::fs::read_dir("/proc").map_err(|_| RuntimeError::io("proc listing"))?;
    let own = process::getpid().as_raw_nonzero().get();
    let mut inspected = 0;
    let mut children = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| RuntimeError::io("proc listing"))?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|v| v.parse().ok())
            .and_then(Pid::from_raw)
        else {
            continue;
        };
        inspected += 1;
        if inspected > limit {
            return Err(RuntimeError::Limit);
        }
        let Some(file) = open_stat(&entry.path())? else {
            continue;
        };
        let Some(bytes) = read_stat(file)? else {
            continue;
        };
        let line = std::str::from_utf8(&bytes).map_err(|_| RuntimeError::io("proc stat parse"))?;
        let (parent, start) = parent_and_start(line).ok_or(RuntimeError::io("proc stat parse"))?;
        if parent == own {
            children.push(Child { pid, start });
        }
    }
    Ok(children)
}

/// Opens a process's `/proc/<pid>/stat`, or `None` when the process is gone: any process may end between the listing
/// of `/proc` and this open (RT-I-064).
pub(super) fn open_stat(process: &std::path::Path) -> Result<Option<std::fs::File>, RuntimeError> {
    match std::fs::File::open(process.join("stat")) {
        Ok(file) => Ok(Some(file)),
        Err(e) if gone(&e) => Ok(None),
        Err(_) => Err(RuntimeError::io("proc stat open")),
    }
}

/// Reads an opened `stat` file, bounded, or `None` when its process ended after the open: the read then fails with
/// ESRCH (RT-I-064).
pub(super) fn read_stat(file: std::fs::File) -> Result<Option<Vec<u8>>, RuntimeError> {
    let mut bytes = Vec::new();
    match file.take(STAT_BYTES + 1).read_to_end(&mut bytes) {
        Ok(_) => {}
        Err(e) if gone(&e) => return Ok(None),
        Err(_) => return Err(RuntimeError::io("proc stat read")),
    }
    if bytes.len() as u64 > STAT_BYTES {
        return Err(RuntimeError::Limit);
    }
    Ok(Some(bytes))
}

/// Whether a `/proc/<pid>` file's error says its process is gone (ENOENT or ESRCH), not that the reaper failed.
fn gone(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
        || error.raw_os_error() == Some(Errno::SRCH.raw_os_error())
}

/// `/proc/<pid>/stat`'s parent pid and starttime: the 4th and 22nd fields, counted after the command's closing
/// parenthesis since a command may hold spaces and parentheses.
pub(super) fn parent_and_start(stat: &str) -> Option<(i32, u64)> {
    let (_, fields) = stat.rsplit_once(") ")?;
    let fields: Vec<&str> = fields.split_whitespace().collect();
    Some((fields.get(1)?.parse().ok()?, fields.get(19)?.parse().ok()?))
}

#[cfg(test)]
#[path = "linux_tests.rs"]
mod tests;
