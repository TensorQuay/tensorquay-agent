//! A run's end that the gateway writes itself, for a task whose person may no longer run it (GW-I-461): its runtime is
//! gone, and the next one must find nothing to go on with.
use super::EventStore;
use crate::GatewayError;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tqa_types::{ConversationId, EndCause, ErrorCode, Event, RunId, Seq, ServerFrame};

/// Every writer takes the row lock the end decides under, so its place stays free; a gap still reads again.
const ATTEMPTS: u32 = 5;
const PAGE: u32 = 200;

impl EventStore {
    /// Ends the run that `conversation`'s history leaves open, as cancelled. A recorded message whose run hasn't
    /// started gets that run and its end: the next runtime would otherwise start it by itself. Nothing to end writes
    /// nothing. Only once the task's sandbox is gone.
    ///
    /// # Errors
    /// Storage failure; a place in the history that stays taken.
    pub(crate) async fn end_run(&self, conversation: &ConversationId) -> Result<(), GatewayError> {
        self.end_run_for(conversation, None).await
    }

    /// As [`Self::end_run`], and the end says why its person may no longer run it (GW-I-637).
    ///
    /// # Errors
    /// As [`Self::end_run`].
    pub(crate) async fn end_run_for(
        &self,
        conversation: &ConversationId,
        cause: Option<EndCause>,
    ) -> Result<(), GatewayError> {
        let mut attempt = 1;
        loop {
            match self.write_end(conversation, cause).await {
                Err(GatewayError::Protocol(ErrorCode::SeqGap)) if attempt < ATTEMPTS => {
                    attempt += 1;
                }
                done => return done,
            }
        }
    }

    /// Decides and writes in one transaction under the conversation's row lock, which every append takes: an end that
    /// overlaps it waits, then finds the run ended and writes nothing (GW-I-490). It ends the cut run even if the task
    /// may run again by now: a runtime that found the run open would resume it.
    async fn write_end(
        &self,
        conversation: &ConversationId,
        cause: Option<EndCause>,
    ) -> Result<(), GatewayError> {
        let id = crate::conversations::uuid(conversation)?;
        let node = self.hub.node(conversation)?;
        crate::io::bounded(self.timeout, &self.cancel, async {
            let _admission = node
                .append
                .acquire()
                .await
                .map_err(|_| GatewayError::Cancelled)?;
            let mut transaction = self.pool.begin().await?;
            let state =
                sqlx::query_scalar!("SELECT state FROM conversations WHERE id=$1 FOR UPDATE", id)
                    .fetch_optional(&mut *transaction)
                    .await?
                    .ok_or(GatewayError::NotFound)?;
            if state != "active" {
                return Err(GatewayError::Conflict("conversation_deleted"));
            }
            let frames = self.the_end(&mut transaction, id, cause).await?;
            let mut stored = Vec::with_capacity(frames.len());
            for frame in frames {
                let frame = crate::wire::validated(&frame)?;
                let sequence = crate::wire::sequence(&frame)
                    .ok_or(GatewayError::BadRequest("journal frame must be sequenced"))?;
                let sequence = crate::wire::db_sequence(sequence)?;
                let done = self
                    .persist_in(&mut transaction, id, sequence, &frame)
                    .await?;
                stored.push((frame, done));
            }
            transaction.commit().await?;
            for (frame, done) in stored {
                self.committed(id, done);
                self.telemetry.batch(1);
                self.telemetry.event(&frame);
                node.publish(frame);
            }
            Ok(())
        })
        .await
    }

    /// The frames that end the run `conversation`'s history leaves open, read under its row lock: none when nothing is
    /// open.
    async fn the_end(
        &self,
        transaction: &mut sqlx::PgConnection,
        id: uuid::Uuid,
        cause: Option<EndCause>,
    ) -> Result<Vec<ServerFrame>, GatewayError> {
        // The run named by the frame's envelope, else by its event.
        let latest = sqlx::query!(
            "SELECT seq, lifecycle AS \"lifecycle!\", COALESCE(run_id, frame->'event'->>'run_id') AS run FROM events \
             WHERE conversation_id=$1 AND lifecycle IS NOT NULL ORDER BY seq DESC LIMIT 1",
            id
        )
        .fetch_optional(&mut *transaction)
        .await?;
        let last = sqlx::query_scalar!("SELECT MAX(seq) FROM events WHERE conversation_id=$1", id)
            .fetch_one(&mut *transaction)
            .await?
            .unwrap_or(0);
        let next = u64::try_from(last).map_err(|_| GatewayError::StoreUnavailable)? + 1;
        if let Some(open) = latest
            .as_ref()
            .filter(|latest| matches!(latest.lifecycle.as_str(), "run.started" | "run.resumed"))
        {
            let run: RunId = open
                .run
                .as_deref()
                .and_then(|run| run.parse().ok())
                .ok_or(GatewayError::StoreUnavailable)?;
            return Ok(vec![ended(next, run, cause)?]);
        }
        let after = latest.map_or(0, |latest| latest.seq);
        let Some(message) = self.message_after(transaction, id, after).await? else {
            return Ok(Vec::new());
        };
        // The run that its runtime would have started for it (tqa-core's `run_id_for_message`).
        let run: RunId = format!("r-{message}")
            .parse()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        let started = Event::RunStarted {
            run_id: run.clone(),
        };
        Ok(vec![
            frame(next, &run, started)?,
            ended(next + 1, run, cause)?,
        ])
    }

    /// The last message recorded after `after`, the latest run's last word; read in the end's transaction, whose
    /// connection is the only one it holds.
    async fn message_after(
        &self,
        transaction: &mut sqlx::PgConnection,
        id: uuid::Uuid,
        mut after: i64,
    ) -> Result<Option<Seq>, GatewayError> {
        let mut found = None;
        loop {
            let frames = self.page_in(transaction, id, after, PAGE).await?;
            let Some(last) = frames.last().and_then(crate::wire::sequence) else {
                return Ok(found);
            };
            after = crate::wire::db_sequence(last)?;
            found = frames.iter().rev().find_map(message).or(found);
        }
    }
}

/// The place of a recorded message.
fn message(frame: &ServerFrame) -> Option<Seq> {
    match frame {
        ServerFrame::Event {
            seq,
            event: Event::MessageUser { .. },
            ..
        } => Some(*seq),
        _ => None,
    }
}

fn ended(seq: u64, run: RunId, cause: Option<EndCause>) -> Result<ServerFrame, GatewayError> {
    frame(
        seq,
        &run.clone(),
        Event::RunCancelled { run_id: run, cause },
    )
}

fn frame(seq: u64, run: &RunId, event: Event) -> Result<ServerFrame, GatewayError> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: Some(run.clone()),
        step: None,
        ts: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| GatewayError::StoreUnavailable)?,
        event,
    })
}

#[cfg(test)]
#[path = "outside_tests.rs"]
mod tests;
