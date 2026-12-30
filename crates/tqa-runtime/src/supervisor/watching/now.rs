//! Which watchers run now, told to the gateway outside the journal (`watchers.now`, revision 19). A run's frames are
//! contiguous, so it journals a watcher's start and stop only after its call's result (RT-I-129); here they are told at once, and after
//! each registration, as a gateway that started again knows nothing (RT-I-107).
use crate::{WallClock, link::Control, watchers::Watchers};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use tqa_types::{RunningWatcher, ServerFrame, WATCHERS_NOW_REVISION};

/// The gateway's registrations of this runtime, for the task that tells it.
pub(super) struct Telling(watch::Sender<Registered>);

#[derive(Clone, Copy, Default)]
struct Registered {
    times: u64,
    /// The gateway reads the frame.
    reads: bool,
}

impl Telling {
    /// Starts telling, until `closing`: each change of `watchers`, and how they stand at each registration.
    pub(super) fn open(
        watchers: Watchers,
        controls: mpsc::Sender<Control>,
        wall_clock: Arc<dyn WallClock>,
        closing: CancellationToken,
    ) -> Self {
        let (sender, registered) = watch::channel(Registered::default());
        tokio::spawn(async move {
            let telling = tell(watchers, controls, wall_clock, registered);
            tokio::select! {
                () = closing.cancelled() => {}
                () = telling => {}
            }
        });
        Self(sender)
    }

    /// The runtime registered, again or for the first time, with a gateway that announces `revision`.
    pub(super) fn registered(&self, revision: Option<u16>) {
        self.0.send_modify(|registered| {
            registered.times += 1;
            registered.reads = revision >= Some(WATCHERS_NOW_REVISION);
        });
    }
}

async fn tell(
    watchers: Watchers,
    controls: mpsc::Sender<Control>,
    wall_clock: Arc<dyn WallClock>,
    mut registered: watch::Receiver<Registered>,
) {
    let mut listing = watchers.changes();
    let mut started: HashMap<String, String> = HashMap::new();
    loop {
        let more = tokio::select! {
            more = listing.changed() => more,
            more = registered.changed() => more,
        };
        if more.is_err() {
            return;
        }
        let running = running(&watchers, &mut started, wall_clock.as_ref()).await;
        if !registered.borrow().reads {
            continue;
        }
        let frame = ServerFrame::WatchersNow { watchers: running };
        if controls.send(Control { frame, sent: None }).await.is_err() {
            return;
        }
    }
}

/// The watchers that run now, each with the time it was first seen, which `started` keeps.
async fn running(
    watchers: &Watchers,
    started: &mut HashMap<String, String>,
    wall_clock: &dyn WallClock,
) -> Vec<RunningWatcher> {
    let listed = watchers.list().await;
    started.retain(|id, _| listed.iter().any(|watcher| watcher.id == *id));
    let mut running = Vec::with_capacity(listed.len());
    for watcher in listed {
        let known = started.get(&watcher.id).cloned();
        let Some(started_at) = known.or_else(|| wall_clock.timestamp().ok()) else {
            tracing::warn!("watchers: the clock gave no time, so a watcher isn't told");
            continue;
        };
        started.insert(watcher.id.clone(), started_at.clone());
        running.push(RunningWatcher {
            id: watcher.id,
            command: watcher.command,
            started_at,
        });
    }
    running
}
