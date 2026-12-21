//! What ended a Take over when its sandbox ended under it (ADR-0039 section 6, amended 19 Dec 2026). The manager notes
//! the cause when a teardown begins, before it destroys anything, so the relay finds it when the bridge closes, at once
//! or during its wait for a new one (GW-I-500, GW-I-502).
use crate::manager::Teardown;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use tqa_types::{ConversationId, ScreenEnded, ScreenEndedWhy};

/// A hand-back's cause that a sandbox's end gives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Cause {
    /// The sandbox ended, and why.
    SandboxEnded(ScreenEndedWhy),
    /// The person's right to the task ended, which ends its sandbox.
    AccessChanged,
}

impl Cause {
    /// How the notice says it: `ended`, and `why` with a sandbox's end only.
    pub(crate) const fn ended(self) -> (ScreenEnded, Option<ScreenEndedWhy>) {
        match self {
            Self::SandboxEnded(why) => (ScreenEnded::SandboxEnded, Some(why)),
            Self::AccessChanged => (ScreenEnded::AccessChanged, None),
        }
    }
}

/// The cause a teardown gives a held screen; `None` for a deleted task, whose notices go with it. Idle, the lifetime,
/// giving way, the hand-over and an administrator's Stop never end a held screen (GW-I-498, GW-I-499); should one ever
/// come, it reads `other`, never a page that closed. The match is exhaustive, so a new reason needs its cause here.
pub(crate) const fn cause(reason: Teardown) -> Option<Cause> {
    match reason {
        Teardown::WorkspaceAccess | Teardown::PersonOff => Some(Cause::AccessChanged),
        // StartFailed too: a Take over needs a running desktop, so a start failure that ends one is an unexpected stop,
        // and a loss the worker finds ends that way, never as `Lost` (found by GW-I-500's first run, 21 Dec 2026).
        Teardown::Lost
        | Teardown::RepeatedLoss
        | Teardown::Refused
        | Teardown::Reconcile
        | Teardown::Unconfirmed
        | Teardown::StartFailed => Some(Cause::SandboxEnded(ScreenEndedWhy::Lost)),
        Teardown::EnvironmentSwitch | Teardown::RuntimeUpdate => {
            Some(Cause::SandboxEnded(ScreenEndedWhy::EnvironmentChanged))
        }
        Teardown::TaskDeleted => None,
        Teardown::HandOver
        | Teardown::Eviction
        | Teardown::Administrator
        | Teardown::WorkspaceDeleted
        | Teardown::TeamStopped
        | Teardown::Idle
        | Teardown::Lifetime
        | Teardown::LifetimeBusy
        | Teardown::Quota
        | Teardown::Retry
        | Teardown::Stray => Some(Cause::SandboxEnded(ScreenEndedWhy::Other)),
    }
}

/// The causes noted for held screens whose sandbox began to end, until the relay takes them or a new Take over begins.
/// In memory only: a restart ends every Take over as `restart`.
static NOTED: LazyLock<Mutex<HashMap<ConversationId, Cause>>> = LazyLock::new(Mutex::default);

/// A teardown of `conversation`'s sandbox has begun: noted when its screen is held, the first cause kept (a loss that a
/// retry follows stays a loss).
pub(crate) fn note(conversation: &ConversationId, reason: Teardown) {
    let Some(cause) = cause(reason) else {
        return;
    };
    if !super::taken_over(conversation) {
        return;
    }
    if let Ok(mut noted) = NOTED.lock() {
        noted.entry(conversation.clone()).or_insert(cause);
    }
}

/// The cause noted for `conversation`, taken.
pub(crate) fn take(conversation: &ConversationId) -> Option<Cause> {
    NOTED.lock().ok()?.remove(conversation)
}

/// Forgets what was noted for `conversation`: a new Take over begins on a live sandbox.
pub(crate) fn forget(conversation: &ConversationId) {
    if let Ok(mut noted) = NOTED.lock() {
        noted.remove(conversation);
    }
}

#[cfg(test)]
#[path = "cause_tests.rs"]
mod tests;
