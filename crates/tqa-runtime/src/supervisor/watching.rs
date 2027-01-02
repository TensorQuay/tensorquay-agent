//! The task's watchers (ADR-0042): `tqa-watch`'s socket; their starts, wakes and ends journaled between runs.
mod now;

use crate::journal::{Journal, LogSize};
use crate::link::Control;
use crate::notices::Notices;
use crate::watchers::{
    MAX_WATCHERS, StoppedBy, WAKE_BYTES, WAKE_GAP, WAKE_LINES, WatcherEvent, WatcherSettings,
    Watchers,
};
use crate::{RuntimeDeps, RuntimeError};
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::{
    sync::{Mutex, mpsc, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use tqa_core::EventContext;
use tqa_types::{Event, WatcherEndReason, WatcherExit};

/// The most watcher events waiting for the supervisor.
const EVENT_QUEUE: usize = 64;

/// What the supervisor keeps of the task's watchers.
pub(super) struct Watching {
    pub watchers: Watchers,
    /// Ends `tqa-watch`'s socket.
    socket: CancellationToken,
    /// Tells the forwarder to send what is left and end.
    closing: CancellationToken,
    /// What the forwarder needs, until the session's first registration has journaled its environment.
    waiting: Option<Forwarding>,
    forwarder: Option<tokio::task::JoinHandle<()>>,
    /// The session is a Desktop's: its watchers get the display too.
    pub desktop: Arc<AtomicBool>,
    /// Held by a run from the history it is given to its end, and by the forwarder while it journals a notice: a run's
    /// frames are contiguous (the core refuses any other sequence), so a notice never takes one of its sequences, and a
    /// run started after a notice is given it (RT-I-079).
    gate: Arc<Mutex<()>>,
    /// Tells the gateway at once which ones run, as the journal can't while a call runs (RT-I-107).
    telling: now::Telling,
}

/// The forwarder's channel and outlets.
struct Forwarding {
    events: mpsc::Receiver<(String, WatcherEvent)>,
    journal: Arc<Journal>,
    gate: Arc<Mutex<()>>,
}

/// The socket name this runtime listens on: `tqa-watch`, or a test's own; a runtime built for tests listens only when
/// its test names one.
fn socket_name(deps: &RuntimeDeps) -> Option<String> {
    #[cfg(feature = "testing")]
    {
        deps.testing
            .watch_socket
            .lock()
            .ok()
            .and_then(|name| name.clone())
    }
    #[cfg(not(feature = "testing"))]
    {
        let _ = deps;
        Some(crate::watch_protocol::SOCKET.to_owned())
    }
}

/// The task's watchers, with the shell's environment and no host keys, and `tqa-watch`'s socket. Their events wait
/// for [`Watching::forward`].
pub(super) fn open(
    deps: &RuntimeDeps,
    journal: Arc<Journal>,
    controls: mpsc::Sender<Control>,
) -> Watching {
    let (sender, events) = mpsc::channel(EVENT_QUEUE);
    let desktop = Arc::new(AtomicBool::new(false));
    let gate = Arc::new(Mutex::new(()));
    let workspace = deps.config.workspace.clone();
    let proxy = deps.config.proxy.clone();
    let bundle = deps.config.state_dir.join("host-ca-bundle.pem");
    let on_desktop = desktop.clone();
    let home = workspace.join(".tqa").join("home");
    let watchers = Watchers::new(
        WatcherSettings {
            logs: workspace.join(".tqa").join("watch"),
            workspace,
            gap: WAKE_GAP,
            max: MAX_WATCHERS,
        },
        deps.cleanup.supervised(),
        sender,
        Arc::new(move |command: &mut tokio::process::Command| {
            tqa_tools::builtin::BackgroundEnvironment {
                home: home.clone(),
                proxy: proxy.clone(),
                ca_bundle: bundle.is_file().then(|| bundle.clone()),
                desktop: on_desktop.load(Ordering::Relaxed),
            }
            .apply(command);
        }),
    );
    let socket = CancellationToken::new();
    if let Some(name) = socket_name(deps) {
        match crate::watch_socket::bind(&name) {
            Ok(listener) => {
                tokio::spawn(crate::watch_socket::serve(
                    listener,
                    watchers.clone(),
                    socket.clone(),
                ));
            }
            Err(error) => {
                tracing::warn!(%error, "watchers: tqa-watch's socket couldn't be opened; watchers are off");
            }
        }
    }
    let closing = CancellationToken::new();
    let telling = now::Telling::open(
        watchers.clone(),
        controls,
        deps.wall_clock.clone(),
        closing.clone(),
    );
    Watching {
        watchers,
        socket,
        closing,
        waiting: Some(Forwarding {
            events,
            journal,
            gate: gate.clone(),
        }),
        forwarder: None,
        desktop,
        gate,
        telling,
    }
}

impl Watching {
    /// From the session's first registration, once its environment is journaled: the forwarder journals the
    /// watchers' notices and sends their wakes, in their order, apart from the supervisor's loop (a journal write waits
    /// for the supervisor to take the frames before it, so the loop never waits for one). Never before: the
    /// registration's own environment frame must be the next one it reads.
    pub(super) fn forward(&mut self) {
        if let Some(forwarding) = self.waiting.take() {
            self.forwarder = Some(tokio::spawn(forward(forwarding, self.closing.clone())));
        }
    }

    /// The session's registration, the first or a later one, with a gateway that announces `revision`.
    pub(super) fn registered(&self, revision: Option<u16>) {
        self.telling.registered(revision);
    }

    /// The gate a run holds from the history it is given to its end, and anything else that journals apart from the
    /// forwarder and must find its own frame next.
    pub(super) fn gate(&self) -> Arc<Mutex<()>> {
        self.gate.clone()
    }

    /// The person's Stop watchers: each stops in its own time, its end coming back as an event.
    pub(super) fn stop_for_person(&self) {
        let watchers = self.watchers.clone();
        tokio::spawn(async move { watchers.stop_all(StoppedBy::Person).await });
    }

    /// The sandbox ends: every watcher stops, and its end is journaled before the journal closes.
    pub(super) async fn end(&mut self) {
        self.socket.cancel();
        self.watchers.stop_all(StoppedBy::SandboxEnd).await;
        self.closing.cancel();
        if let Some(forwarder) = self.forwarder.take() {
            let _ = forwarder.await;
        }
    }
}

/// Journals each watcher's start, wakes and end, in their order, whenever no run holds the gate (a run's frames are
/// contiguous: RT-I-079), until `closing`; then what is left, and ends. A run writes the starts and stops made in it
/// itself, after its tool results (RT-I-129). A wake made during a run waits for its end, as the turn it starts would
/// anyway; one made while the link is down is in the journal, replayed at the redial (RT-I-080).
/// One the log has no room for waits, with all after it, until the log was shortened (RT-I-111).
async fn forward(forwarding: Forwarding, closing: CancellationToken) {
    let Forwarding {
        mut events,
        journal,
        gate,
    } = forwarding;
    let waiting = journal.notices();
    let mut log = journal.log();
    // The log had no room: how often it had been shortened by then, and when to try all the same.
    let mut full: Option<(u64, Instant)> = None;
    loop {
        tokio::select! {
            biased;
            held = gate.clone().lock_owned(), if !waiting.queue().is_empty() && full.is_none() => {
                // Read first, so a log shortened from here on counts.
                let shortened = log.borrow_and_update().shortened;
                if !journal_waiting(&waiting, &journal).await {
                    full = Some((shortened, Instant::now() + TRY_AGAIN));
                }
                drop(held);
            }
            () = room(&mut log, full) => full = None,
            next = events.recv() => match next {
                Some((id, event)) => take(id, event, &mut waiting.queue()),
                None => break,
            },
            () = closing.cancelled() => {
                while let Ok((id, event)) = events.try_recv() {
                    take(id, event, &mut waiting.queue());
                }
                break;
            }
        }
    }
    // The end: every run has ended by now (the supervisor joins them first), so the gate is free; bounded all the same.
    let held = tokio::time::timeout(CLOSING_WAIT, gate.lock_owned()).await;
    loop {
        // Let go at once: never held while the journal writes.
        let next = waiting.queue().pop_front();
        let Some(event) = next else { break };
        journal_notice(event, &journal).await;
    }
    drop(held);
}

/// How long notices wait for room in a log that doesn't get shorter: a full disk may have room again.
const TRY_AGAIN: std::time::Duration = std::time::Duration::from_secs(30);
/// The most notices that wait. A watcher's lines join its waiting wake, so only many starts and ends come near it.
const WAITING: usize = 1024;

/// Ends when the log was shortened since it was `full`, or it is time to try again; never while it wasn't full.
async fn room(log: &mut watch::Receiver<LogSize>, full: Option<(u64, Instant)>) {
    let Some((before, until)) = full else {
        return std::future::pending().await;
    };
    let shorter = log.wait_for(|size| size.shortened != before);
    let _ = tokio::time::timeout_at(until, shorter).await;
}

/// Keeps `waiting` within its bound: the oldest wake goes first, since a start or an end left out would leave the
/// gateway with a wrong list of what runs.
fn bound(waiting: &mut VecDeque<Event>) {
    while waiting.len() > WAITING {
        let oldest = waiting
            .iter()
            .position(|event| matches!(event, Event::WatcherWoke { .. }))
            .unwrap_or(0);
        waiting.remove(oldest);
        tracing::warn!("watchers: too many notices wait; the oldest is left out");
    }
}

/// How long the forwarder's last events wait for the gate when the sandbox ends.
const CLOSING_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Queues what watcher `id`'s event journals. Its lines join its wake still waiting, within a wake's bounds, so the run
/// after a long one reads them in one turn; its exit wakes the task and is journaled as its end; a stop by the agent or
/// the person takes its waiting wakes with it, never sent (RT-I-080), while one at the sandbox's end leaves them, as
/// they told of something that happened.
fn take(id: String, event: WatcherEvent, waiting: &mut VecDeque<Event>) {
    match event {
        WatcherEvent::Started { command } => waiting.push_back(Event::WatcherStarted {
            watcher: id,
            command,
        }),
        WatcherEvent::Printed { lines, left_out } => {
            let joined = waiting.iter_mut().rev().find_map(|event| match event {
                Event::WatcherWoke {
                    watcher,
                    lines,
                    left_out,
                    exit: None,
                } if *watcher == id => Some((lines, left_out)),
                _ => None,
            });
            match joined {
                Some((into, over)) => join(into, over, lines, left_out),
                None => waiting.push_back(Event::WatcherWoke {
                    watcher: id,
                    lines,
                    left_out,
                    exit: None,
                }),
            }
        }
        WatcherEvent::Exited { status, last } => {
            waiting.push_back(Event::WatcherWoke {
                watcher: id.clone(),
                lines: Vec::new(),
                left_out: 0,
                exit: Some(WatcherExit {
                    status: status.clone(),
                    last,
                }),
            });
            waiting.push_back(Event::WatcherEnded {
                watcher: id,
                reason: WatcherEndReason::Exited,
                status: Some(status),
            });
        }
        WatcherEvent::Stopped { by } => {
            if matches!(by, StoppedBy::Agent | StoppedBy::Person) {
                waiting.retain(
                    |event| !matches!(event, Event::WatcherWoke { watcher, .. } if *watcher == id),
                );
            }
            waiting.push_back(Event::WatcherEnded {
                watcher: id,
                reason: match by {
                    StoppedBy::Agent => WatcherEndReason::StoppedByAgent,
                    StoppedBy::Person => WatcherEndReason::StoppedByPerson,
                    StoppedBy::SandboxEnd => WatcherEndReason::SandboxEnded,
                },
                status: None,
            });
        }
    }
    bound(waiting);
}

/// Adds `more` lines to a waiting wake's `lines` within a wake's bounds (the first kept, as the watcher's own pacing
/// keeps them); the rest are counted in `left_out`.
fn join(lines: &mut Vec<String>, left_out: &mut u32, more: Vec<String>, more_left_out: u32) {
    let mut bytes: usize = lines.iter().map(String::len).sum();
    for line in more {
        if lines.len() < WAKE_LINES && bytes + line.len() <= WAKE_BYTES {
            bytes += line.len();
            lines.push(line);
        } else {
            *left_out = left_out.saturating_add(1);
        }
    }
    *left_out = left_out.saturating_add(more_left_out);
}

/// Journals what waits, in order; `false` when the log has no room for the first of what is left. Only then is a notice
/// kept: nothing of it was written, so it can't come twice.
async fn journal_waiting(waiting: &Notices, journal: &Journal) -> bool {
    loop {
        // Let go at once: never held while the journal writes.
        let next = waiting.queue().pop_front();
        let Some(event) = next else { return true };
        match journal.append(event.clone(), EventContext::default()).await {
            Ok(_) => {}
            Err(RuntimeError::Io(cause)) if cause.no_room() => {
                tracing::warn!(%cause, "watchers: a watcher's notice waits for room in the journal");
                waiting.queue().push_front(event);
                return false;
            }
            Err(error) => not_journaled(&error),
        }
    }
}

/// A watcher's last notice into the journal; the sandbox ends, so nothing waits any more.
async fn journal_notice(event: Event, journal: &Journal) {
    if let Err(error) = journal.append(event, EventContext::default()).await {
        not_journaled(&error);
    }
}

fn not_journaled(error: &RuntimeError) {
    tracing::warn!(%error, "watchers: a watcher's notice wasn't journaled");
}

#[cfg(test)]
#[path = "watching_tests.rs"]
mod tests;
