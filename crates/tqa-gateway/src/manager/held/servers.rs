//! A turn goes only to a runtime that was told the tool servers and connectors its task has now (GW-I-483). A runtime takes
//! another list with a new registration alone, at the next run's start (ADR-0011), and a tool server runs inside the
//! sandbox, where nothing else could refuse its calls. So a link told others is ended: its runtime dials again on the
//! same sandbox, its watchers running on, and the turn goes with the new list. A profile's tools it never takes: a lead that
//! brings a helper back can have fewer than before, and then the helper gets a new sandbox, also under a running watcher:
//! a right was taken away, and the helper is told of the watcher's end (GW-I-482).
use super::Turns;
use crate::{
    GatewayError,
    link::Told,
    manager::{SandboxManager, Slot},
};
use std::time::Duration;
use tokio::time::Instant;
use tqa_types::ConversationId;

/// How long nothing of an upload, a download or a snapshot may move before a turn waits for it no longer: as long as for a
/// link that is away. A download whose reader has gone quiet would else keep a server that was taken away.
const STILL: Duration = Duration::from_mins(2);
/// How long a turn waits at most in all, however well they go on.
const IN_USE_WAIT: Duration = Duration::from_mins(10);

impl Turns {
    /// The runtime knows its servers: the next change waits anew for what needs the link then.
    fn servers_known(&self) {
        self.lock().changed_since = None;
    }

    /// Whether the link may end now: nothing needs it (`in_use`: for how long nothing of what does has moved), or the turn
    /// has waited long enough.
    fn may_end_link(&self, in_use: Option<Duration>) -> bool {
        let mut state = self.lock();
        let since = *state.changed_since.get_or_insert_with(Instant::now);
        in_use.is_none_or(|still| still >= STILL || since.elapsed() >= IN_USE_WAIT)
    }
}

impl SandboxManager {
    /// `409 sandbox_not_ready` while the task's runtime wasn't told the servers it has now; its link is then ended, once
    /// nothing needs it any more. Asked before each turn goes, so a change by its person, by a lead that brings it back or
    /// by an administrator counts from the next message, whichever way it came.
    pub(super) async fn knows_its_servers(
        &self,
        id: &ConversationId,
        slot: &Slot,
    ) -> Result<(), GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let record = self
            .bounded(crate::link::record(&self.services.pool, conversation))
            .await?;
        let now = crate::link::given(&self.config, &self.services.settings.current(), &record)?;
        match self.services.links.was_told(id, &now)? {
            Told::These => {
                slot.turns.servers_known();
                return Ok(());
            }
            Told::Others { profile, in_use } if slot.turns.may_end_link(in_use) => {
                if profile {
                    tracing::info!(conversation_id = %id, "the task's tools changed: the next turn waits for a new sandbox");
                    self.retire_for_switch(id, crate::manager::Teardown::RuntimeUpdate)?;
                    return Err(GatewayError::Conflict("sandbox_not_ready"));
                }
                tracing::info!(conversation_id = %id, "the task's servers changed: its runtime registers again before the next turn");
                self.services.links.remove(id)?;
            }
            Told::Others { .. } | Told::NotYet => {}
        }
        Err(GatewayError::Conflict("sandbox_not_ready"))
    }
}

#[cfg(test)]
mod tests {
    use super::{IN_USE_WAIT, STILL, Turns};
    use std::time::Duration;

    // TEST: GW-I-483
    /// At once when nothing needs the link; else after two minutes without a move, or ten in all; and the next change waits
    /// anew.
    #[tokio::test(start_paused = true)]
    async fn gw_i_483_a_moving_upload_is_waited_for_and_a_still_one_is_not() {
        let second = Duration::from_secs(1);
        let turns = Turns::default();
        assert!(turns.may_end_link(None));
        turns.servers_known();
        assert!(!turns.may_end_link(Some(STILL.saturating_sub(second))));
        assert!(
            turns.may_end_link(Some(STILL)),
            "nothing moved for two minutes"
        );
        tokio::time::advance(IN_USE_WAIT.saturating_sub(second)).await;
        assert!(!turns.may_end_link(Some(second)), "it goes on");
        tokio::time::advance(second).await;
        assert!(turns.may_end_link(Some(second)), "ten minutes in all");
        turns.servers_known();
        assert!(
            !turns.may_end_link(Some(second)),
            "another change, another wait"
        );
    }
}
