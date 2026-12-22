//! A runtime link that takes nothing, for tests of what waits on a stalled link (GW-I-427), and whether a task has a
//! link, for tests of what follows its end (GW-I-555). Only with the `testing` feature, never in a release build
//! (REL-U-009).
use super::Gateway;
use crate::GatewayError;

/// A link from [`Gateway::stalled_link_for_test`]. Dropped, it closes: the frames waiting on it fail as a lost link's do.
#[must_use]
pub struct StalledLink(crate::link::Registration);

impl StalledLink {
    /// How many frames wait on the link, never taken.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.0.actions.len()
    }
}

impl Gateway {
    /// Links `id`'s runtime of `sandbox` at `revision` with a link that takes nothing: while the returned hold lives, a
    /// frame for the task waits as one for a runtime that stopped reading does (GW-I-427). Only with the `testing`
    /// feature, never in a release build (REL-U-009).
    ///
    /// # Errors
    /// `429 busy` when the link table is full; the gateway stopping.
    pub fn stalled_link_for_test(
        &self,
        id: &tqa_types::ConversationId,
        sandbox: crate::SandboxId,
        revision: u16,
    ) -> Result<StalledLink, GatewayError> {
        self.state
            .links
            .register_at(id.clone(), sandbox, revision)
            .map(StalledLink)
    }

    /// Whether `id`'s runtime is linked, as the gateway sees it: a link that dropped counts until its end is read. Only
    /// with the `testing` feature, never in a release build (REL-U-009).
    #[must_use]
    pub fn runtime_linked_for_test(&self, id: &tqa_types::ConversationId) -> bool {
        self.state.links.connected(id)
    }
}
