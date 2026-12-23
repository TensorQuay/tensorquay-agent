//! A sandbox that runs, but whose runtime has had no link for two minutes while work waits, counts as lost (GW-I-588). Its
//! runtime dials again within seconds of any cut (RT-I-095); one that hasn't by then can't: it hangs, it is gone while
//! its container runs on, or it is from before 18.6.2 and never noticed that its connection had ended. A sandbox that is
//! only starting never comes here: passes begin once its runtime has registered, which `[sandbox] ready_seconds` bounds.
use super::{SandboxManager, idle::Idle, lease};
use crate::GatewayError;
use std::time::Duration;
use tqa_sandbox::ReadinessSource as _;
use tqa_types::ConversationId;

/// How long work waits for a running sandbox's link. As long as for its network (`OFF_NETWORK_WAIT`).
const LINK_WAIT: Duration = Duration::from_mins(2);
/// Two passes at most this far apart saw the time between them. In a longer gap the gateway itself couldn't look (its
/// database was away, the machine slept), and no runtime could link either: that says nothing about this one. Also how
/// often it is asked whether work waits, while a sandbox without a link stays for hours.
const WATCHED: Duration = Duration::from_secs(5);
/// Longer than any sandbox lives: whatever it was handed and never journaled is still in flight here.
const EVER: Duration = Duration::from_hours(24 * 365);

impl SandboxManager {
    /// Whether the running sandbox counts as lost, for want of a link that work waits for. Not while a person holds its
    /// screen, which only they end (GW-I-503).
    pub(super) async fn link_lost(
        &self,
        id: &ConversationId,
        idle: &mut Idle,
    ) -> Result<bool, GatewayError> {
        if self.services.links.is_ready(id).await {
            idle.linked();
            return Ok(false);
        }
        let held = crate::screen::taken_over(id);
        if !idle.asks_if_work_waits(LINK_WAIT, WATCHED, held) || !self.work_waits(id).await? {
            return Ok(false);
        }
        tracing::warn!(conversation_id = %id, wait_seconds = LINK_WAIT.as_secs(),
            "work waited for a running sandbox whose runtime isn't linked: it counts as lost");
        Ok(true)
    }

    /// Whether something waits that a new sandbox could do. A run left open is not to be cut short for it, as it may go on
    /// inside; unless its person stopped it (GW-I-589).
    async fn work_waits(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        if let Some(stopped) = self.open_run_stopped(id).await? {
            return Ok(stopped);
        }
        let conversation = crate::conversations::uuid(id)?;
        self.bounded(async {
            let mut connection = self.services.pool.acquire().await?;
            let queued = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='queued')", conversation)
                .fetch_one(&mut *connection)
                .await?;
            Ok(queued.unwrap_or(false) || lease::turn_in_flight(&mut connection, conversation, EVER).await?)
        })
        .await
    }
}
