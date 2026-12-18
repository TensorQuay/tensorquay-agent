//! GW-I-467: the places nobody began on. Work gets its place in the transaction that stores it, and whoever stored it
//! starts the place's worker after the commit. A request whose sender left in between, or that ran out of time there,
//! never did: the work stood in the task unanswered, and the place stayed taken until the gateway started again.

use super::SandboxManager;
use crate::GatewayError;
use std::sync::{Arc, atomic::Ordering};
use tqa_types::ConversationId;

impl SandboxManager {
    /// Gives a worker to every place that has none: at once where work waits, and after ten seconds where none does (a
    /// file request that left). A worker someone else starts at the same moment is the same one.
    ///
    /// # Errors
    /// Storage failure, or the slot table unavailable.
    pub(super) async fn begin_unbegun(self: &Arc<Self>) -> Result<(), GatewayError> {
        let places = self
            .bounded(async {
                Ok(sqlx::query_scalar!(
                    "SELECT s.conversation_id FROM sandbox_instances s WHERE s.phase='starting' \
                     AND (s.created_at<CURRENT_TIMESTAMP-interval '10 seconds' OR EXISTS (SELECT 1 FROM idempotency i \
                     WHERE i.conversation_id=s.conversation_id AND i.execution_status='queued'))"
                )
                .fetch_all(&self.services.pool)
                .await?)
            })
            .await?;
        for place in places {
            let id: ConversationId = place
                .to_string()
                .parse()
                .map_err(|_| GatewayError::StoreUnavailable)?;
            if self.begun(&id)? {
                continue;
            }
            tracing::info!(conversation_id = %id, "a place nobody began on gets its worker");
            // A full slot table is the next pass's: this runs in every one.
            if let Err(error) = self.schedule(&id) {
                tracing::warn!(conversation_id = %id, code = error.code(), "a place nobody began on waits for the next pass");
            }
        }
        Ok(())
    }

    /// Whether the task has its worker, or the removal of its old sandbox comes first and starts what follows.
    fn begun(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        Ok(self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(id)
            .is_some_and(|slot| {
                slot.running.load(Ordering::Acquire)
                    || slot.unconfirmed.load(Ordering::Acquire)
                    || slot.retrying.load(Ordering::Acquire)
            }))
    }
}
