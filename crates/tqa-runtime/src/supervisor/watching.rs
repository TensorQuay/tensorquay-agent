//! The task's watchers (ADR-0042): `tqa-watch`'s socket, their notices journaled, their wakes sent to the gateway.
use crate::RuntimeDeps;
use crate::journal::Journal;
use crate::link::Control;
use crate::watchers::{MAX_WATCHERS, StoppedBy, WAKE_GAP, WatcherEvent, WatcherSettings, Watchers};
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;
use tqa_core::{EventContext, EventSink};
use tqa_types::{Event, ServerFrame, WatcherEndReason, WatcherExit};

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
}

/// The forwarder's channel and outlets.
struct Forwarding {
    events: mpsc::Receiver<(String, WatcherEvent)>,
    journal: Arc<Journal>,
    controls: mpsc::Sender<Control>,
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

/// The task's watchers, with the shell's environment and no host keys, and `tqa-watch`'s socket. Their notices and
/// wakes wait for [`Watching::forward`].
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
    Watching {
        watchers,
        socket,
        closing: CancellationToken::new(),
        waiting: Some(Forwarding {
            events,
            journal,
            controls,
            gate: gate.clone(),
        }),
        forwarder: None,
        desktop,
        gate,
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

/// Sends each watcher's wakes at once and journals its start and end, in their order, whenever no run holds the gate
/// (a run's frames are contiguous: RT-I-079), until `closing`; then what is left, and ends. A wake never waits for a
/// notice: the gateway queues the turn it starts behind the run anyway.
async fn forward(forwarding: Forwarding, closing: CancellationToken) {
    let Forwarding {
        mut events,
        journal,
        controls,
        gate,
    } = forwarding;
    let mut notices: VecDeque<Event> = VecDeque::new();
    loop {
        tokio::select! {
            biased;
            held = gate.clone().lock_owned(), if !notices.is_empty() => {
                while let Some(event) = notices.pop_front() {
                    journal_notice(event, &journal).await;
                }
                drop(held);
            }
            next = events.recv() => match next {
                Some((id, event)) => take(frames(id, event), &mut notices, &controls),
                None => break,
            },
            () = closing.cancelled() => {
                while let Ok((id, event)) = events.try_recv() {
                    take(frames(id, event), &mut notices, &controls);
                }
                break;
            }
        }
    }
    // The end: every run has ended by now (the supervisor joins them first), so the gate is free; bounded all the same.
    let held = tokio::time::timeout(CLOSING_WAIT, gate.lock_owned()).await;
    while let Some(event) = notices.pop_front() {
        journal_notice(event, &journal).await;
    }
    drop(held);
}

/// How long the forwarder's last notices wait for the gate when the sandbox ends.
const CLOSING_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// A wake to the gateway now; a notice to wait for the gate.
fn take(frames: Vec<Frame>, notices: &mut VecDeque<Event>, controls: &mpsc::Sender<Control>) {
    for frame in frames {
        match frame {
            Frame::Journaled(event) => notices.push_back(event),
            Frame::Wake(frame) => {
                if controls.try_send(Control { frame, sent: None }).is_err() {
                    tracing::warn!("watchers: a wake couldn't be queued for the gateway");
                }
            }
        }
    }
}

/// A watcher's notice into the journal.
async fn journal_notice(event: Event, journal: &Journal) {
    if journal.emit(event, EventContext::default()).await.is_err() {
        tracing::warn!("watchers: a watcher's notice wasn't journaled");
    }
}

/// What a watcher's event becomes.
enum Frame {
    /// A notice in the transcript.
    Journaled(Event),
    /// A wake for the gateway, never journaled.
    Wake(ServerFrame),
}

/// A watcher's start and end are journaled; its lines and its exit wake the task.
fn frames(id: String, event: WatcherEvent) -> Vec<Frame> {
    match event {
        WatcherEvent::Started { command } => vec![Frame::Journaled(Event::WatcherStarted {
            watcher: id,
            command,
        })],
        WatcherEvent::Printed { lines, left_out } => vec![Frame::Wake(ServerFrame::TaskWake {
            watcher: id,
            lines,
            left_out,
            exit: None,
        })],
        WatcherEvent::Exited { status, last } => vec![
            Frame::Wake(ServerFrame::TaskWake {
                watcher: id.clone(),
                lines: Vec::new(),
                left_out: 0,
                exit: Some(WatcherExit {
                    status: status.clone(),
                    last,
                }),
            }),
            Frame::Journaled(Event::WatcherEnded {
                watcher: id,
                reason: WatcherEndReason::Exited,
                status: Some(status),
            }),
        ],
        WatcherEvent::Stopped { by } => vec![Frame::Journaled(Event::WatcherEnded {
            watcher: id,
            reason: match by {
                StoppedBy::Agent => WatcherEndReason::StoppedByAgent,
                StoppedBy::Person => WatcherEndReason::StoppedByPerson,
                StoppedBy::SandboxEnd => WatcherEndReason::SandboxEnded,
            },
            status: None,
        })],
    }
}
