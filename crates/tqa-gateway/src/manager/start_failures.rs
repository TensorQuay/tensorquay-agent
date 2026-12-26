//! Why the last start for a task ended. The next start reads it once, and may then take the environment's current image; a
//! page opened before that start is told of it. The messages that weren't sent name the cause for longer: until a newer
//! failure, or the task's end (GW-I-648). In memory only: after a restart of the gateway a page has the general words
//! again, and the first start for a run that is still open keeps its image.
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};
use tqa_types::{ErrorCode, StartCause};
use uuid::Uuid;

/// How a start ended: the code every page knows, and beside it why, where that can be told apart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ended {
    pub code: ErrorCode,
    pub cause: Option<StartCause>,
}

#[derive(Clone, Copy, Debug)]
struct Kept {
    ended: Ended,
    /// A start has begun since.
    begun: bool,
}

/// By task: no more than the tasks whose start ended by itself since the gateway began.
#[derive(Default)]
pub(super) struct StartFailures(Mutex<HashMap<Uuid, Kept>>);

impl StartFailures {
    fn kept(&self) -> MutexGuard<'_, HashMap<Uuid, Kept>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn keep(&self, task: Uuid, ended: Ended) {
        let begun = false;
        self.kept().insert(task, Kept { ended, begun });
    }

    /// Why the last start ended, while there has been none since.
    fn last(&self, task: Uuid) -> Option<Ended> {
        let kept = self.kept().get(&task).copied()?;
        (!kept.begun).then_some(kept.ended)
    }

    /// The cause that the task's unsent messages name, also while a later start goes on. It isn't dropped when that one
    /// registers: an environment that runs out of memory over its history registers first.
    fn cause(&self, task: Uuid) -> Option<StartCause> {
        self.kept().get(&task)?.ended.cause
    }

    /// The next start begins: whether the one before it ended by itself, said once.
    pub(super) fn begin(&self, task: Uuid) -> bool {
        self.kept()
            .get_mut(&task)
            .is_some_and(|kept| !std::mem::replace(&mut kept.begun, true))
    }

    /// A newer failure whose cause isn't known: the older one's is not its own.
    pub(super) fn unknown(&self, task: Uuid) {
        if let Some(kept) = self.kept().get_mut(&task) {
            kept.ended.cause = None;
        }
    }

    /// The task is over.
    pub(super) fn forget(&self, task: Uuid) {
        self.kept().remove(&task);
    }
}

impl super::SandboxManager {
    /// Why the task's last start ended, when it has had none since.
    pub(crate) fn start_failure(&self, task: Uuid) -> Option<Ended> {
        self.start_failures.last(task)
    }

    /// Why the messages of the task that weren't sent weren't, where that is known.
    pub(crate) fn unsent_cause(&self, task: Uuid) -> Option<StartCause> {
        self.start_failures.cause(task)
    }
}

/// What is known beside a stored start failure's code; nothing beside a failure of another kind.
pub(crate) fn cause(stored: ErrorCode, known: Option<StartCause>) -> Option<StartCause> {
    matches!(
        stored,
        ErrorCode::SandboxFailed | ErrorCode::RuntimeStartFailed
    )
    .then_some(known)
    .flatten()
}

#[cfg(test)]
#[path = "start_failures_tests.rs"]
mod tests;
