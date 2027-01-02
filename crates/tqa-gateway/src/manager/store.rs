use super::SandboxManager;
use crate::GatewayError;
use sqlx::{Postgres, Transaction};
use tqa_types::ConversationId;
use uuid::Uuid;

/// What a new sandbox's lease adds to its start's own bound (create budget and readiness wait): the admission and the
/// first heartbeat's own delays.
const START_LEASE_MARGIN: std::time::Duration = std::time::Duration::from_secs(30);

/// The outcome of admitting accepted work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Admission {
    /// A sandbox exists or may be created now.
    Admitted,
    /// The sandbox is retiring; its worker starts a new one for the queued work when it is gone.
    Retiring,
    /// No slot is free (or the owner is at the per-user cap): the work waits in the fair queue.
    Waiting,
    /// Another task's sandbox holds the workspace's write lease; `handoff` says it may be retired now.
    WaitingForWorkspace(super::lease::Block),
}

impl SandboxManager {
    pub(super) async fn reset_record(&self, id: Uuid) -> Result<(), GatewayError> {
        self.bounded(async {
            sqlx::query!("UPDATE sandbox_instances SET sandbox_id=NULL,phase='starting',started_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE conversation_id=$1", id)
                .execute(&self.services.pool).await?;
            Ok(())
        }).await
    }

    /// The record is for the replacement now, and what its lost sandbox had been handed is settled as at any sandbox's end
    /// (`settle`): its token is revoked and its removal confirmed, so nothing is left that could still take a message, and
    /// one that never reached the journal is the replacement's first turn (GW-I-574). Each replacement gets it: how often a
    /// task's sandbox may be lost is the limit there is (`losses`), so none counts as put back here. That they were lost is kept
    /// for the end that fails.
    pub(super) async fn starts_anew(&self, task: &ConversationId) -> Result<(), GatewayError> {
        let id = crate::conversations::uuid(task)?;
        let settled = self
            .bounded(async {
                let mut transaction = self.services.pool.begin().await?;
                // As append takes it: what the sandbox journaled is stored, and nothing more comes.
                sqlx::query!("SELECT id FROM conversations WHERE id=$1 FOR UPDATE", id)
                    .fetch_optional(&mut *transaction)
                    .await?;
                let ending = super::settle::Ending::GoesOn;
                let settled = super::settle::settle(
                    &mut transaction,
                    &self.services.storage,
                    id,
                    ending,
                    &super::settle::Before::default(),
                )
                .await?;
                transaction.commit().await?;
                Ok(settled)
            })
            .await?;
        if !settled.lost.is_empty() {
            self.lost.now(id, settled.lost);
        }
        self.reset_record(id).await?;
        if settled.changed {
            self.notify_queue(task, None).await;
        }
        Ok(())
    }

    /// Admits accepted work for a conversation. While its sandbox is retiring the work is accepted and queued:
    /// the row lock keeps the retiring worker from deleting the record before this transaction commits, and that
    /// worker schedules a new sandbox for queued work once retirement ends.
    ///
    /// With `Admitted` for a new sandbox comes its worker's slot, taken before the record (`None` for one that exists):
    /// hold it until the worker is scheduled. A full slot table leaves the work `Waiting`, unrecorded, for the admission
    /// pass, as for a full host. A record without a slot was a stored message answered 429 that no worker or admission
    /// pass would serve (PERF-020 on c16).
    ///
    /// # Errors
    /// Fails only on storage errors: a full host queues the work (`Waiting`) instead of refusing it.
    pub(crate) async fn admit(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        id: Uuid,
    ) -> Result<(Admission, Option<super::SlotHold>), GatewayError> {
        // Serialize the small capacity decision across action keys and process restart boundaries.
        crate::db::queue(transaction, crate::db::Queue::Key(74_271_012)).await?;
        let phase = sqlx::query_scalar!(
            "SELECT phase FROM sandbox_instances WHERE conversation_id=$1 FOR UPDATE",
            id
        )
        .fetch_optional(&mut **transaction)
        .await?;
        if phase.as_deref() == Some("destroying") {
            return Ok((Admission::Retiring, None));
        }
        let mut held = None;
        if phase.is_none() {
            // Its environment's file system is being built: the pass admits it once that is there (GW-I-745).
            if self.start_awaits_build(transaction, id).await? {
                return Ok((Admission::Waiting, None));
            }
            // One read-write mount per workspace: a held lease comes before any slot.
            let building = self.services.rootfs_builds.under_way();
            let caps = self.waiter_caps(&building);
            if let Some(block) = super::lease::block(transaction, id, caps).await? {
                return Ok((Admission::WaitingForWorkspace(block), None));
            }
            // Turns on one workspace go in acceptance order here too, not only in the admission pass (GW-I-251).
            if super::lease::behind_older_waiter(transaction, id, caps).await? {
                return Ok((Admission::Waiting, None));
            }
            let count = sqlx::query_scalar!("SELECT count(*) FROM sandbox_instances")
                .fetch_one(&mut **transaction)
                .await?
                .unwrap_or(0);
            let owned = sqlx::query_scalar!("SELECT count(*) FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id WHERE c.owner_id=(SELECT owner_id FROM conversations WHERE id=$1)", id)
                .fetch_one(&mut **transaction)
                .await?
                .unwrap_or(0);
            // A desktop environment also waits for a free Desktop (`desktop.max_sessions`, ADR-0039).
            let desktop = sqlx::query!("SELECT EXISTS(SELECT 1 FROM conversations c JOIN templates t ON t.name=c.template WHERE c.id=$1 AND 'desktop'=ANY(t.capabilities)) AS \"desktop!\", (SELECT count(*) FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id JOIN templates t ON t.name=c.template WHERE 'desktop'=ANY(t.capabilities)) AS \"live!\"", id)
                .fetch_one(&mut **transaction)
                .await?;
            let limits = self.services.settings.current().limits;
            if count >= i64::from(limits.slots)
                || owned >= i64::from(limits.per_user)
                || (desktop.desktop && desktop.live >= i64::from(limits.desktop_max_sessions))
            {
                return Ok((Admission::Waiting, None));
            }
            let Some(slot) = self.hold_slot(id)? else {
                return Ok((Admission::Waiting, None));
            };
            held = Some(slot);
            // The sandbox keeps the timers it was admitted with; a later override applies to the next one (ADR-0028). A
            // watcher in the journal so far was an earlier sandbox's, however short a time ago it started (GW-I-537).
            sqlx::query!(
                "INSERT INTO sandbox_instances (conversation_id,idle_seconds,max_lifetime_seconds,watchers_after) VALUES ($1,$2,$3,(SELECT COALESCE(max(seq),0) FROM events WHERE conversation_id=$1))",
                id,
                i32::try_from(limits.idle_seconds).map_err(|_| GatewayError::StoreUnavailable)?,
                i32::try_from(limits.max_lifetime_seconds).map_err(|_| GatewayError::StoreUnavailable)?
            )
            .execute(&mut **transaction)
            .await?;
        }
        sqlx::query!("UPDATE sandbox_instances SET last_action_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE conversation_id=$1",id).execute(&mut **transaction).await?;
        // A new sandbox's lease covers its whole start: nothing renews it until the runtime's first heartbeat, and a
        // start may take its create budget and readiness wait (GW-I-247, a slow start isn't handed over mid-start).
        let ttl = if phase.is_none() {
            self.config.workspaces.lease_ttl.max(
                self.config.sandbox.create_budget()
                    + self.config.sandbox.ready()
                    + START_LEASE_MARGIN,
            )
        } else {
            self.config.workspaces.lease_ttl
        };
        super::lease::take(transaction, id, ttl).await?;
        Ok((Admission::Admitted, held))
    }

    pub(super) async fn admit_conversation(&self, id: &ConversationId) -> Result<(), GatewayError> {
        self.admit_in(id, false).await.map(|_| ())
    }

    /// Admits a conversation from the slot queue only while it still has queued work, checked under the admission
    /// lock: false when a cancel that committed first withdrew it (GW-I-173). A cancel after this finds the slot
    /// granted.
    pub(super) async fn admit_waiting_work(
        &self,
        id: &ConversationId,
    ) -> Result<bool, GatewayError> {
        self.admit_in(id, true).await
    }

    async fn admit_in(&self, id: &ConversationId, needs_work: bool) -> Result<bool, GatewayError> {
        let id = crate::conversations::uuid(id)?;
        self.bounded(async {
            let mut tx = self.services.pool.begin().await?;
            let state =
                sqlx::query_scalar!("SELECT state FROM conversations WHERE id=$1 FOR SHARE", id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .ok_or(GatewayError::NotFound)?;
            if state != "active" {
                return Err(GatewayError::Conflict("conversation_deleted"));
            }
            // Whichever path asks: its person may have lost the workspace since (GW-I-461). Waiting work is withdrawn by
            // the next admission pass. This spares a place; what keeps the sandbox from starting is `create`'s question.
            let refused = crate::workspaces::may_run::why_not(&mut tx, id).await?;
            match refused {
                Some(_) if needs_work => return Ok(false),
                Some(why) => return Err(why.refusal()),
                None => {}
            }
            if needs_work && !self.still_waiting(&mut tx, id).await? {
                return Ok(false);
            }
            // A new instance cannot start until the retiring owner has released the record, or while the work
            // waits for a slot; the admission task starts it later.
            if self.admit(&mut tx, id).await?.0 != Admission::Admitted {
                return Err(GatewayError::Busy);
            }
            tx.commit().await?;
            Ok(true)
        })
        .await
    }

    /// Whether the conversation still has queued work, or an open run or an unanswered message in the line (GW-I-478,
    /// GW-I-559), under the admission lock:
    /// the conversation's lock, then the admission lock, as `mark_closing` takes them (`admit` takes the admission lock
    /// again, which a transaction already holding it passes).
    async fn still_waiting(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
    ) -> Result<bool, GatewayError> {
        crate::db::queue(tx, crate::db::Queue::Key(74_271_012)).await?;
        let queued = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='queued')",
            id
        )
        .fetch_one(&mut **tx)
        .await?
        .unwrap_or(false);
        Ok(queued
            || (self.in_line(id)
                && (crate::events::run_activity(&mut **tx, id)
                    .await?
                    .unfinished()
                    || !crate::events::unanswered(tx, &self.services.storage, id)
                        .await?
                        .is_empty())))
    }

    pub(super) async fn mark_closing(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        self.close_when(id, Closing::Always).await
    }

    /// As [`Self::mark_closing`] for a sandbox idle past its idle time, unless it got work, or a reason to be kept,
    /// since the pass looked.
    pub(super) async fn mark_idle(
        &self,
        id: &ConversationId,
        idle: &super::idle::Idle,
    ) -> Result<bool, GatewayError> {
        self.close_when(id, Closing::Idle(idle)).await
    }

    /// As [`Self::mark_closing`] for a sandbox picked to make room, unless it got a reason to be kept since, a watcher
    /// that started among them (GW-I-606).
    pub(super) async fn mark_evicted(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        self.close_when(id, Closing::Evicted).await
    }

    /// As [`Self::mark_closing`] for a sandbox whose workspace another task waits for, unless a person holds its screen,
    /// or pinned it while its lease runs: once that ran out it is taken for dead (GW-I-031). Nor while its watcher runs,
    /// whatever the lease says (GW-I-606).
    pub(super) async fn mark_handed_over(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        self.close_when(id, Closing::HandedOver).await
    }

    /// As [`Self::mark_closing`] for one the gateway closes on its own account, unless a person holds its screen.
    pub(super) async fn mark_unless_held(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        self.close_when(id, Closing::UnlessHeld).await
    }

    /// As [`Self::mark_closing`] for an idle sandbox at its lifetime: it takes no new work, so what is queued waits for
    /// its replacement and doesn't keep it. With that as a reason to stay, a message sent during a Take over was never
    /// delivered and the sandbox never retired (GW-I-498).
    pub(super) async fn mark_past_lifetime(
        &self,
        id: &ConversationId,
        idle: &super::idle::Idle,
    ) -> Result<bool, GatewayError> {
        self.close_when(id, Closing::PastLifetime(idle)).await
    }

    async fn close_when(
        &self,
        id: &ConversationId,
        closing: Closing<'_>,
    ) -> Result<bool, GatewayError> {
        let task = id;
        let id = crate::conversations::uuid(id)?;
        let unless_held = !matches!(closing, Closing::Always);
        let idle = match closing {
            Closing::Idle(idle) | Closing::PastLifetime(idle) => Some(idle),
            Closing::Always | Closing::UnlessHeld | Closing::HandedOver | Closing::Evicted => None,
        };
        let queued_waits = matches!(closing, Closing::PastLifetime(_));
        let unless_kept = matches!(closing, Closing::Idle(_) | Closing::Evicted);
        let handed_over = matches!(closing, Closing::HandedOver);
        let unless_watching = matches!(closing, Closing::HandedOver | Closing::Evicted);
        let action = idle.and_then(|idle| idle.action);
        let sequence = idle
            .map(|idle| crate::wire::db_sequence(idle.sequence))
            .transpose()?;
        let closes = self.bounded(async {
            let mut tx=self.services.pool.begin().await?;
            // Match append's conversation lock before the admission lock. A new event or action
            // invalidates this idle observation before retirement can close admission; so does a pin or a kept
            // sign-in, which only the lifetime ends (GW-I-556, GW-I-557).
            sqlx::query!("SELECT id FROM conversations WHERE id=$1 FOR UPDATE", id).fetch_one(&mut *tx).await?;
            crate::db::queue(&mut tx, crate::db::Queue::Key(74_271_012)).await?;
            // Chosen for another task's sake before its watcher started: nothing of it is lost, and it stays.
            if unless_watching && crate::watchers::runs(&mut *tx, id).await? {
                return Ok(false);
            }
            // Only a person ends their Take over (ADR-0039 section 6): asked last, and from here on none begins (GW-I-503).
            if !crate::screen::begin_closing(task, unless_held) {
                return Ok(false);
            }
            let row=sqlx::query!("UPDATE sandbox_instances SET phase='destroying',updated_at=CURRENT_TIMESTAMP WHERE conversation_id=$1 AND ($2::timestamptz IS NULL OR (last_action_at=$2 AND $3=COALESCE((SELECT MAX(seq) FROM events WHERE conversation_id=$1),0) AND ($4 OR NOT EXISTS (SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='queued')))) AND NOT ($5 AND EXISTS (SELECT 1 FROM conversations c WHERE c.id=$1 AND (c.pinned OR (c.keep_sign_in AND EXISTS (SELECT 1 FROM templates t WHERE t.name=c.template AND 'desktop'=ANY(t.capabilities)))))) AND NOT ($6 AND EXISTS (SELECT 1 FROM conversations c JOIN workspaces w ON w.id=c.workspace_id WHERE c.id=$1 AND c.pinned AND w.lease_expires_at>CURRENT_TIMESTAMP)) RETURNING conversation_id",id,action,sequence,queued_waits,unless_kept,handed_over).fetch_optional(&mut *tx).await?;
            tx.commit().await?;
            Ok(row.is_some())
        }).await;
        if !matches!(closes, Ok(true)) {
            crate::screen::closing_over(task);
        }
        closes
    }

    /// Removes the record of a sandbox that is gone, and settles what it left unfinished (`settle`).
    pub(super) async fn forget(
        &self,
        task: &ConversationId,
        ending: super::settle::Ending,
    ) -> Result<(), GatewayError> {
        let id = crate::conversations::uuid(task)?;
        if ending == super::settle::Ending::Over {
            self.start_failures.forget(id);
        }
        let before = super::settle::Before {
            put_back: self.put_back.of(id),
            lost: self.lost.of(id),
        };
        let settled = self.bounded(async {
            let mut transaction = self.services.pool.begin().await?;
            // As append and `close_when` take it: what the sandbox journaled is stored, and nothing more comes.
            sqlx::query!("SELECT id FROM conversations WHERE id=$1 FOR UPDATE", id)
                .fetch_optional(&mut *transaction)
                .await?;
            let settled = super::settle::settle(&mut transaction, &self.services.storage, id, ending, &before).await?;
            sqlx::query!("DELETE FROM sandbox_instances WHERE conversation_id=$1", id)
                .execute(&mut *transaction)
                .await?;
            // The workspace's one read-write mount is gone: its lease is free.
            sqlx::query!("UPDATE workspaces SET lease_conversation_id=NULL, lease_expires_at=NULL WHERE lease_conversation_id=$1", id)
                .execute(&mut *transaction)
                .await?;
            transaction.commit().await?;
            Ok(settled)
        })
        .await?;
        if settled.unanswered {
            // Nothing is queued for it: it waits where an open run does.
            self.stands_in_line(task, None);
        }
        self.put_back.now(id, settled.put_back);
        // Kept over an end that was handed nothing: a start that failed in between is no proof that one takes them.
        if ending == super::settle::Ending::Over || !settled.lost.is_empty() {
            self.lost.now(id, settled.lost);
        }
        if settled.changed {
            crate::actions::started_again::look();
        }
        self.tell_senders(task, settled.untold);
        if !settled.given_up.is_empty() {
            let cause = GatewayError::Sandbox {
                stage: "message",
                cause: "two sandboxes ended without taking it",
            };
            self.report_failure(task, &settled.given_up, &cause).await?;
        } else if settled.changed {
            self.notify_queue(task, None).await;
        }
        // No sandbox has the workspace mounted now: measure it for the quota.
        crate::workspaces::measure_later(
            &self.services.pool,
            &self.services.storage,
            &self.services.tasks,
            id,
        );
        // A slot is free: waiting work may start now.
        self.nudge_admission();
        Ok(())
    }
}

/// Why a sandbox is closed, which says what still keeps it at that moment.
#[derive(Clone, Copy)]
enum Closing<'a> {
    /// Nothing does: its person or an administrator ended it, or it can't go on.
    Always,
    /// Only a person who holds its screen, as in each of the cases below (GW-I-503).
    UnlessHeld,
    /// A pin, while its workspace's lease runs, or a running watcher.
    HandedOver,
    /// Work since `Idle` was read, a pin, or a kept desktop sign-in.
    Idle(&'a super::idle::Idle),
    /// Work since `Idle` was read, but not what is queued: that waits for the replacement.
    PastLifetime(&'a super::idle::Idle),
    /// A pin, a kept desktop sign-in or a running watcher.
    Evicted,
}
