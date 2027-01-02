//! A person's Stop is done when its run has ended, not when it was written into a link: one that nobody read goes out again
//! while the run goes, no sandbox starts on a run that was stopped in the one before it, and what a person had waiting at
//! the Stop goes with the run.
use super::Latest;
use crate::{GatewayError, actions::held, manager::SandboxManager};
use std::time::Duration;
use tqa_types::ConversationId;

impl SandboxManager {
    /// The last Stop (or Send now) of the open `run` goes out again, if it was written longer than `ago` ago. The runtime
    /// passes over one for a run it has already stopped, so one too many does no harm.
    pub(super) async fn stop_again(
        &self,
        id: &ConversationId,
        run: &str,
        ago: Duration,
    ) -> Result<(), GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let routes = held::stop_routes(id, run);
        let again = self
            .bounded(async {
                Ok(sqlx::query!(
                    "UPDATE idempotency SET execution_status='queued',updated_at=CURRENT_TIMESTAMP \
                     WHERE conversation_id=$1 AND execution_status IN ('sending','delivered') \
                     AND updated_at<CURRENT_TIMESTAMP-make_interval(secs=>$3) AND ordinal=(SELECT MAX(s.ordinal) \
                     FROM idempotency s WHERE s.conversation_id=$1 AND s.route=ANY($2))",
                    conversation,
                    &routes,
                    ago.as_secs_f64()
                )
                .execute(&self.services.pool)
                .await?
                .rows_affected())
            })
            .await?;
        if again > 0 {
            tracing::warn!(conversation_id = %id, "a stopped run goes on; its Stop goes out again");
        }
        Ok(())
    }

    /// Ends the run that a sandbox that is gone left open, if its person had stopped it: the next runtime goes on with
    /// whatever run it finds open. Only once that sandbox is gone.
    ///
    /// # Errors
    /// Storage failure.
    pub(in crate::manager) async fn end_stopped_run(
        &self,
        id: &ConversationId,
    ) -> Result<(), GatewayError> {
        if self.open_run_stopped(id).await? != Some(true) {
            return Ok(());
        }
        self.services.events.end_run(id).await?;
        tracing::info!(conversation_id = %id, "the run its person had stopped ended with its sandbox");
        // No runtime says so over a link: whoever asked this task something is told from here.
        let ended = crate::task_messages::Untold::RunEnded(id.clone());
        if self.services.undelivered.send(ended).is_err() {
            tracing::warn!(conversation_id = %id, "a stopped run's asker couldn't be told");
        }
        Ok(())
    }

    /// A run that failed or was stopped drops the messages a person typed that were held behind it; later ones stay. Those
    /// before the first press of its Stop are behind a stopped run, by the order in which they were stored: what a person
    /// writes after it is meant as the next thing. Without a Stop on record (a failure, a Take over) its end counts. A run
    /// someone pressed Send now on drops none: they go out as the next turn. What no person typed stays whatever ended the
    /// run (GW-I-676, GW-I-677): nobody could send it again. A watcher's reports behind a run whose content was refused wait
    /// (ADR-0048 section 14).
    ///
    /// Answers the place of that first press, if the run was stopped by one.
    pub(super) async fn drop_after(
        &self,
        id: &ConversationId,
        conversation: uuid::Uuid,
        messages: &str,
        latest: &Latest,
    ) -> Result<Option<i64>, GatewayError> {
        let reason = match latest.kind.as_str() {
            "run.failed" => "run_failed",
            "run.cancelled" => "run_cancelled",
            _ => return Ok(None),
        };
        // No run, no Send now: the empty route matches no row (a route is never empty).
        let sent_now = latest
            .run
            .as_deref()
            .map_or_else(String::new, |run| held::send_now_route(id, run));
        let stopped = latest
            .run
            .as_deref()
            .filter(|_| latest.kind == "run.cancelled")
            .map_or_else(String::new, |run| held::stop_route(id, run));
        // Behind a stopped run too: the refusal before it still stands (GW-I-735).
        let aside = self
            .bounded(crate::watchers::waiting::put_aside(
                &self.services.pool,
                conversation,
                latest.at,
                &sent_now,
            ))
            .await?;
        let (stop, dropped) = self.bounded(async {
            let stop = sqlx::query_scalar!("SELECT MIN(ordinal) FROM idempotency WHERE conversation_id=$1 AND route=$2", conversation, stopped)
                .fetch_one(&self.services.pool).await?;
            let behind = sqlx::query!("SELECT key,user_id,queued_frame FROM idempotency WHERE conversation_id=$1 AND route=$2 AND held AND execution_status='queued' AND COALESCE(ordinal<$4,created_at<$3) AND NOT EXISTS (SELECT 1 FROM idempotency s WHERE s.conversation_id=$1 AND s.route=$5)", conversation, messages, latest.at, stop, sent_now)
                .fetch_all(&self.services.pool).await?;
            let (keys, users): (Vec<String>, Vec<uuid::Uuid>) = behind
                .into_iter()
                .filter(|row| crate::manager::unsent::typed(row.queued_frame.as_deref()))
                .map(|row| (row.key, row.user_id))
                .unzip();
            if keys.is_empty() {
                return Ok((stop, 0));
            }
            let dropped = sqlx::query!("UPDATE idempotency SET execution_status='failed',execution_error=$3,updated_at=CURRENT_TIMESTAMP WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[])) AND execution_status='queued'", &keys, &users, reason)
                .execute(&self.services.pool).await?.rows_affected();
            Ok((stop, dropped))
        }).await?;
        if dropped > 0 {
            tracing::info!(conversation_id = %id, count = dropped, reason, "held messages dropped with their run");
        }
        if aside > 0 {
            tracing::info!(conversation_id = %id, count = aside, "a watcher's reports wait behind a refused run");
        }
        if aside > 0 || dropped > 0 {
            self.notify_queue(id, None).await;
        }
        Ok(stop)
    }

    /// Whether the person of the run left open had stopped it; `None` when no run is open.
    ///
    /// # Errors
    /// Storage failure.
    pub(in crate::manager) async fn open_run_stopped(
        &self,
        id: &ConversationId,
    ) -> Result<Option<bool>, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let latest = self.latest_lifecycle(conversation).await?;
        match latest.as_ref().and_then(Latest::open) {
            Some(run) => Ok(Some(self.stop_on_record(id, run).await?)),
            None => Ok(None),
        }
    }

    /// Whether a person pressed Stop (or Send now) for `run`, whatever became of the press.
    async fn stop_on_record(&self, id: &ConversationId, run: &str) -> Result<bool, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let routes = held::stop_routes(id, run);
        self.bounded(async {
            Ok(sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND route=ANY($2)) AS \"pressed!\"",
                conversation,
                &routes
            )
            .fetch_one(&self.services.pool)
            .await?)
        })
        .await
    }
}
