//! The watchers' notices that wait for the journal (ADR-0042): a run writes a start and a stop itself, in its own
//! sequence, so an environment lost during that run takes no watcher with it that nobody knew of (RT-I-129); the
//! forwarder writes whatever is left between runs.
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tqa_types::Event;

/// The notices in their order, shared by the forwarder and the journal a run writes to.
#[derive(Debug, Default)]
pub(crate) struct Notices(Mutex<VecDeque<Event>>);

impl Notices {
    /// The queue itself, for a moment: never held across an await.
    pub(crate) fn queue(&self) -> MutexGuard<'_, VecDeque<Event>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The first notice that may stand in a run: a start, or an end with no wake of the same watcher before it. A wake
    /// waits for the run's end, as the turn it starts would anyway, and an end never overtakes it.
    pub(crate) fn in_run(&self) -> Option<Event> {
        let queue = self.queue();
        let mut woke: Vec<&str> = Vec::new();
        for event in queue.iter() {
            match event {
                Event::WatcherWoke { watcher, .. } => woke.push(watcher),
                Event::WatcherEnded { watcher, .. } if woke.contains(&watcher.as_str()) => {}
                event => return Some(event.clone()),
            }
        }
        None
    }

    /// `event` stands in the journal: it waits no more.
    pub(crate) fn written(&self, event: &Event) {
        let mut queue = self.queue();
        if let Some(at) = queue.iter().position(|waiting| waiting == event) {
            queue.remove(at);
        }
    }
}

#[cfg(test)]
#[path = "notices_tests.rs"]
mod tests;
