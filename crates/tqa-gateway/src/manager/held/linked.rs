//! Nothing is handed over while the sandbox's runtime isn't linked, and the log says so once (GW-I-576).
use super::Turns;
use crate::{
    GatewayError,
    manager::{SandboxManager, Slot},
};
use std::time::Duration;
use tqa_sandbox::ReadinessSource as _;
use tqa_types::ConversationId;

impl Turns {
    /// Whether to log now that something waits for the link: once each time it has been away for `bound`, so an ordinary
    /// redial isn't logged, and a long absence isn't logged on every pass.
    fn says_away(&self, bound: Duration) -> bool {
        let mut state = self.lock();
        let away = state
            .away_since
            .is_some_and(|since| since.elapsed() >= bound);
        away && !std::mem::replace(&mut state.away_said, away)
    }
}

impl SandboxManager {
    /// `409 sandbox_not_ready` while the runtime isn't linked, asked before anything is done for a hand-over. Until
    /// 18.6.2 every pass, four a second, claimed the message, minted its keys and tried its snapshot (which a microVM's
    /// workspace can't give without the link), then put it back, with a log line each.
    pub(super) async fn linked(
        &self,
        id: &ConversationId,
        slot: &Slot,
    ) -> Result<(), GatewayError> {
        if self.services.links.is_ready(id).await {
            return Ok(());
        }
        if slot.turns.says_away(self.config.io_timeout()) {
            tracing::warn!(conversation_id = %id, "work waits: the sandbox runs, but its runtime isn't linked");
        }
        Err(GatewayError::Conflict("sandbox_not_ready"))
    }
}
