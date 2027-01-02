//! A turn that the task's runtime is too old to read: its sandbox is replaced once, and if the new one is as old, the turn
//! is withdrawn or refused (ADR-0014, ADR-0042, ADR-0048).
use super::Hand;
use crate::{
    GatewayError,
    manager::{SandboxManager, Teardown},
};
use tqa_types::{ClientFrame, ConversationId};

impl SandboxManager {
    /// A channel's wake about to go to a runtime below revision 16, which couldn't parse it (ADR-0014's amendment of 20
    /// Nov 2026, A4, A10; C-15 of 21 Nov 2026), or a turn no person typed (a watcher's or another task's, ADR-0042)
    /// about to go to one below 17, which would refuse its `origin`; or any message of a task whose person left a part
    /// out, or whose journal holds such a choice, about to go to one below 19, which couldn't read it and would send the
    /// model exactly what was left out (ADR-0048, GW-I-582).
    ///
    /// An upgrade needs nothing from people: a sandbox older than the turn (it predates the environment's current image)
    /// is replaced, as an administrator's stop does (the task resumes on its files, at its environment's current image),
    /// and the turn waits queued for the new one. A sandbox that started after the turn already runs the current image, so
    /// replacing it can't help: the turn is withdrawn, for a channel's wake the channel told once that the member can't be
    /// woken, and for another task's message its sender told in a turn from this task (review of #270, F3); a person's
    /// message is refused with the reason and kept with its text, as one whose environment never started.
    ///
    /// This runs only between runs (messages wait for a run's end), so a run in progress is never cut short. The choice
    /// rests on stored times, so a gateway restart neither repeats nor loses it; the channel's notice is stored with the
    /// withdrawal, while a sender's notice follows it, so a gateway that stops between the two leaves that sender untold
    /// (review of #270, round 2: rare, as it needs a target still on an older runtime after an upgrade).
    pub(super) async fn withhold(
        &self,
        id: &ConversationId,
        conversation: uuid::Uuid,
        (key, user): (&str, uuid::Uuid),
        frame: Option<&[u8]>,
    ) -> Result<Hand, GatewayError> {
        let Some((_, revision)) = self.services.links.sandbox(id) else {
            return Ok(Hand::Over);
        };
        if revision >= tqa_types::LEFT_OUT_REVISION {
            return Ok(Hand::Over);
        }
        let chosen = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                super::left_out::stands(&mut connection, conversation).await
            })
            .await?;
        let Some(Ok(ClientFrame::UserMessage {
            text,
            channel_wake,
            origin,
            ..
        })) = frame.map(ClientFrame::parse)
        else {
            return Ok(Hand::Over);
        };
        let needs = match (&channel_wake, &origin) {
            _ if chosen => tqa_types::LEFT_OUT_REVISION,
            (_, Some(_)) => tqa_types::WATCHERS_REVISION,
            (Some(_), None) => tqa_types::CHANNEL_WAKE_REVISION,
            (None, None) => return Ok(Hand::Over),
        };
        if revision >= needs {
            return Ok(Hand::Over);
        }
        let older = self
            .bounded(async {
                Ok(sqlx::query_scalar!(
                    "SELECT s.created_at < i.created_at AS \"older!\" FROM sandbox_instances s \
                     JOIN idempotency i ON i.conversation_id = s.conversation_id \
                     WHERE s.conversation_id = $1 AND i.key = $2 AND i.user_id = $3",
                    conversation,
                    key,
                    user
                )
                .fetch_optional(&self.services.pool)
                .await?
                .unwrap_or(false))
            })
            .await?;
        if older {
            tracing::info!(conversation_id = %id, revision,
                "a turn waits while the task's sandbox is replaced: its runtime is too old to read it");
            self.retire_for_switch(id, Teardown::RuntimeUpdate)?;
            return Ok(Hand::Replacing);
        }
        if let Some(wake) = channel_wake {
            return self.withdraw_wake(id, (key, user), &wake, revision).await;
        }
        if origin.is_none() {
            return self.refuse_for_choice(id, (key, user), revision).await;
        }
        // A watcher's turn: its watcher ran in a sandbox that is gone, so nobody waits to be told. Another task's
        // message: its sender waits for an answer, so it is told (review of #270, F3), unless this is that notice.
        self.bounded(async {
            sqlx::query!(
                "DELETE FROM idempotency WHERE key = $1 AND user_id = $2 AND execution_status = 'queued'",
                key,
                user
            )
            .execute(&self.services.pool)
            .await?;
            Ok(())
        })
        .await?;
        if !self.say_back(id, (key, user), origin.as_deref(), text) {
            tracing::info!(conversation_id = %id, revision,
                "a watcher's turn was withdrawn: the task's replaced sandbox still runs a runtime too old to read it");
        }
        Ok(Hand::Withdrawn)
    }

    /// Refuses to make a sandbox that could only end while it starts: its image's runtime is below 19, and the task's
    /// journal holds what its person left out, or its next turn would (ADR-0048, GW-I-582). The image is asked, not the
    /// revision the task's last runtime announced: that one says nothing of an environment rebuilt since.
    pub(in crate::manager) async fn refuse_too_old_for_choice(
        &self,
        id: &ConversationId,
        engine: &dyn tqa_sandbox::SandboxBackend,
        image: &tqa_sandbox::ImageRef,
    ) -> Result<(), GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let stands = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                super::left_out::stands(&mut connection, conversation).await
            })
            .await?;
        if !stands {
            return Ok(());
        }
        let has = engine
            .image_revision(image)
            .await
            .map_err(crate::manager::failure("create"))?;
        match has {
            Some(has) if has < tqa_types::LEFT_OUT_REVISION => {
                Err(GatewayError::RuntimeTooOld(tqa_types::RuntimeTooOld {
                    needs: tqa_types::LEFT_OUT_REVISION,
                    has,
                }))
            }
            _ => Ok(()),
        }
    }

    /// Refuses a message that somebody can send again, with its reason and its text kept, like one whose environment never
    /// started (GW-I-322): the task's new sandbox runs a runtime that can't follow what the person left out.
    async fn refuse_for_choice(
        &self,
        id: &ConversationId,
        (key, user): (&str, uuid::Uuid),
        revision: u16,
    ) -> Result<Hand, GatewayError> {
        self.bounded(crate::manager::failed_actions::store(
            &self.services.pool,
            crate::conversations::uuid(id)?,
            crate::manager::failed_actions::Which::One(key, user),
            crate::actions::held::RUNTIME_TOO_OLD,
            Some(tqa_types::StartCause::TooOld.as_str()),
        ))
        .await?;
        tracing::warn!(conversation_id = %id, revision,
            "a message was refused: the task's replaced sandbox still runs a runtime too old to leave out what its person chose");
        self.notify_queue(id, None).await;
        Ok(Hand::Withdrawn)
    }

    /// For another task's message withdrawn here, hands it to the gateway to tell its sender (review of #270, F3);
    /// never for such a notice itself. Whether it was another task's message.
    fn say_back(
        &self,
        id: &ConversationId,
        (key, user): (&str, uuid::Uuid),
        origin: Option<&tqa_types::TurnOrigin>,
        text: String,
    ) -> bool {
        let Some(tqa_types::TurnOrigin::Task { task, hop, .. }) = origin else {
            return false;
        };
        if crate::task_messages::is_undelivered(key) {
            return true;
        }
        let undelivered = crate::task_messages::Undelivered {
            key: key.to_owned(),
            person: user,
            sender: task.clone(),
            target: id.clone(),
            hop: *hop,
            text,
            why: crate::task_messages::Why::TooOld,
        };
        self.tell_senders(id, vec![undelivered]);
        tracing::info!(conversation_id = %id,
            "a task message was withdrawn: the task's replaced sandbox still runs a runtime too old to read it");
        true
    }

    /// Withdraws a channel's wake its member's runtime can't read, and tells the channel once.
    async fn withdraw_wake(
        &self,
        id: &ConversationId,
        (key, user): (&str, uuid::Uuid),
        wake: &tqa_types::ChannelWake,
        revision: u16,
    ) -> Result<Hand, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let channel = uuid::Uuid::parse_str(wake.channel.as_str())
            .map_err(|_| GatewayError::StoreUnavailable)?;
        let said = self
            .bounded(async {
                let mut transaction = self.services.pool.begin().await?;
                sqlx::query!(
                    "DELETE FROM idempotency WHERE key = $1 AND user_id = $2 AND execution_status = 'queued'",
                    key,
                    user
                )
                .execute(&mut *transaction)
                .await?;
                // Named as Members names it to everyone, never by its task's title (SEC-044): the page shows its owner
                // the title of their own unnamed agent from the notice's member id (C-15).
                let name = crate::channels::wake::member_name(&mut transaction, (channel, conversation)).await?;
                let said = crate::channels::wake::unreachable(
                    &mut transaction,
                    (channel, conversation),
                    &name,
                    "runtime",
                )
                .await?;
                transaction.commit().await?;
                Ok(said)
            })
            .await?;
        if let Some(seq) = said {
            self.services.channels.published(channel, seq);
        }
        tracing::info!(conversation_id = %id, revision,
            "a channel wake was withheld: the task's replaced sandbox still runs a runtime too old to read it");
        Ok(Hand::Withdrawn)
    }
}
