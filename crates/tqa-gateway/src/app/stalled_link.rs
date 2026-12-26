//! A runtime link that takes nothing, for tests of what waits on a stalled link (GW-I-427), whether a task has a link,
//! for tests of what follows its end (GW-I-555), and how often the open pages were asked about (GW-I-624). Only with the
//! `testing` feature, never in a release build (REL-U-009).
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
    /// How often the open pages were asked about so far (GW-I-624). Only with the `testing` feature, never in a release
    /// build (REL-U-009).
    #[must_use]
    pub fn looks_for_test(&self) -> u64 {
        self.state.looking.begun_for_test()
    }

    /// Every web preview's link counts as unused for its whole time from now on (GW-I-624). Only with the `testing`
    /// feature, never in a release build (REL-U-009).
    pub fn previews_unused_for_test(&self) {
        self.state.site_passes.unused_for_test();
    }

    /// Links `id`'s runtime of `sandbox` at `revision` with a link that takes nothing: while the returned hold lives, a
    /// frame for the task waits as one for a runtime that stopped reading does (GW-I-427). Only with the `testing`
    /// feature, never in a release build (REL-U-009).
    ///
    /// # Errors
    /// `404` for a task that isn't active; `429 busy` when the link table is full; a store failure; the gateway stopping.
    pub async fn stalled_link_for_test(
        &self,
        id: &tqa_types::ConversationId,
        sandbox: crate::SandboxId,
        revision: u16,
    ) -> Result<StalledLink, GatewayError> {
        let state = &self.state;
        let conversation = crate::conversations::uuid(id)?;
        let record = crate::link::record(&state.pool, conversation).await?;
        let given = crate::link::given(&state.config, &state.settings.current(), &record)?;
        let link = state.links.register_at(id.clone(), sandbox, revision)?;
        // It had its session before it stopped reading: a turn goes only over a link that was told its servers (GW-I-483).
        state.links.told(id, link.generation, given)?;
        Ok(StalledLink(link))
    }

    /// Whether `id`'s runtime is linked, as the gateway sees it: a link that dropped counts until its end is read. Only
    /// with the `testing` feature, never in a release build (REL-U-009).
    #[must_use]
    pub fn runtime_linked_for_test(&self, id: &tqa_types::ConversationId) -> bool {
        self.state.links.connected(id)
    }
}
