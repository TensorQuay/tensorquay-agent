//! The runs that wait for a place (GW-I-478): open in the journal, with no sandbox and no slot for one. They wait in the
//! queue the messages wait in and by its order: first the person with the fewest sandboxes running, then whoever began to
//! wait first. A run that comes back to the queue begins to wait then, so it goes after its person's older messages.
//!
//! Known limit: on one workspace a waiting run isn't an older waiter. Who goes first there is read from the stored
//! messages alone (`lease`), so a task that holds the workspace and always has its next turn queued keeps it out.
//!
//! In memory only. That a run is open is the store's knowledge, and the next start finds it there; what is kept here is
//! since when it waits. An entry says only that its task's last worker ended for want of a place: the queue reads from
//! the store whether its run is still open, its task still there and without a sandbox, so a stale entry (a task
//! deleted while it waited) serves nothing, and one goes when its task's worker runs again.
use super::SandboxManager;
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};
use time::OffsetDateTime;
use tqa_types::ConversationId;
use uuid::Uuid;

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;

#[derive(Default)]
pub(super) struct Line(Mutex<HashMap<Uuid, OffsetDateTime>>);

impl Line {
    /// `id` waits since `since`, or since it first came when it waits already.
    fn enter(&self, id: Uuid, since: OffsetDateTime) {
        self.entries().entry(id).or_insert(since);
    }

    /// `id` waits no more; since when it did.
    fn leave(&self, id: Uuid) -> Option<OffsetDateTime> {
        self.entries().remove(&id)
    }

    fn holds(&self, id: Uuid) -> bool {
        self.entries().contains_key(&id)
    }

    /// Who waits and since when, as the queue's query takes them: two columns in one order.
    fn columns(&self) -> (Vec<Uuid>, Vec<OffsetDateTime>) {
        self.entries().iter().map(|(id, at)| (*id, *at)).unzip()
    }

    /// Nothing panics while it holds the lock, and a map of times is whole after any step.
    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, OffsetDateTime>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SandboxManager {
    /// `id` found no place: an open run of its own goes on when there is one. `since` is when it began to wait, if it
    /// has stood in the line before.
    pub(super) fn stands_in_line(&self, id: &ConversationId, since: Option<OffsetDateTime>) {
        if let Ok(id) = crate::conversations::uuid(id) {
            self.admission
                .line
                .enter(id, since.unwrap_or_else(OffsetDateTime::now_utc));
        }
    }

    /// `id`'s worker runs; since when it had waited.
    pub(super) fn leaves_the_line(&self, id: &ConversationId) -> Option<OffsetDateTime> {
        let id = crate::conversations::uuid(id).ok()?;
        self.admission.line.leave(id)
    }

    pub(super) fn in_line(&self, id: Uuid) -> bool {
        self.admission.line.holds(id)
    }

    /// The tasks in the line, for the administrator's count of what waits; the store says which of them still do.
    pub(crate) fn runs_in_line(&self) -> Vec<Uuid> {
        self.line().0
    }

    pub(super) fn line(&self) -> (Vec<Uuid>, Vec<OffsetDateTime>) {
        self.admission.line.columns()
    }
}
