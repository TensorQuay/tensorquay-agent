//! Missing instances are replaced without terminating the run's authoritative history.
use super::losses::{Next, Retry};
use super::settle::Ending;
use super::{SandboxManager, Slot, failure};
use crate::GatewayError;
use std::sync::Arc;
use tqa_sandbox::{SandboxError, SandboxHandle};
use tqa_types::{
    ConversationId, ErrorCode, SandboxRecovery, SandboxState, SandboxSummary, ServerFrame,
    StartCause,
};

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;

/// What became of a sandbox the worker checked.
pub(super) enum Recovery {
    /// It is there.
    Present,
    /// It was lost and has been replaced by this one.
    Replaced(SandboxHandle),
    /// It was lost; its replacement waits for its delay.
    Waiting,
    /// It was lost too often and retired as failed, or its removal is retried in the background.
    Stopped,
}

struct Record {
    conversation_id: uuid::Uuid,
    sandbox_id: Option<String>,
    phase: String,
    /// Where the task runs (its workspace's backend, recorded on the task).
    backend: String,
}

/// What became of a record's sandbox, at the gateway's start.
#[derive(Debug, Eq, PartialEq)]
enum Found {
    /// A microVM whose engine is unavailable now (beside Docker): unknown, not gone. Its record stays, holding its place
    /// and its workspace, so nothing starts a second instance on the workspace's image; the next start that connects
    /// the engine finds it, keeps it or removes it.
    EngineAway,
    /// It was being removed when the gateway stopped.
    Retiring,
    /// It runs.
    Running(SandboxHandle),
    /// It isn't there any more, or never was.
    Gone,
}

fn found(record: &Record, live: &[SandboxHandle], unlisted: &[tqa_sandbox::BackendKind]) -> Found {
    let kind = match record.backend.as_str() {
        "firecracker" => tqa_sandbox::BackendKind::Firecracker,
        _ => tqa_sandbox::BackendKind::Docker,
    };
    if unlisted.contains(&kind) {
        return Found::EngineAway;
    }
    if record.phase == "destroying" {
        return Found::Retiring;
    }
    live.iter()
        .find(|handle| {
            record.sandbox_id.as_deref() == Some(&handle.id)
                && record.conversation_id.to_string() == handle.conversation_id.as_str()
        })
        .cloned()
        .map_or(Found::Gone, Found::Running)
}

/// How long a sandbox may run without an address on its network before it counts as lost. Its network can be cut for a moment
/// and come back (an engine restarting its networks, a person's `docker network disconnect` and `connect`), and then its
/// processes, its open files and its connection live on (GW-I-318); one that stays off can never reach the gateway again
/// (GW-I-572). A gateway that starts doesn't wait: it takes one without an address as lost.
const OFF_NETWORK_WAIT: std::time::Duration = std::time::Duration::from_mins(2);

/// How a sandbox that was running is kept as ended.
const fn lost_for(cause: Option<StartCause>) -> super::start_failures::Ended {
    super::start_failures::Ended {
        code: ErrorCode::SandboxFailed,
        cause,
    }
}

/// Why no further replacement is started.
#[derive(Clone, Copy, Debug)]
enum GivenUp {
    /// One after another ended, the last for this reason, when it is known.
    Ended(Option<StartCause>),
    /// None could be created: the engine refused, or the disk is full.
    NotCreated,
}

impl GivenUp {
    /// Why, where it is known.
    const fn cause(self) -> Option<StartCause> {
        match self {
            Self::Ended(why) => why,
            Self::NotCreated => None,
        }
    }

    /// How the sentence about it goes on.
    const fn words(self) -> &'static str {
        match self {
            Self::Ended(Some(StartCause::Memory)) => {
                " because it ran out of memory; start a new task in the same workspace, or give this environment more memory"
            }
            Self::Ended(Some(StartCause::Killed)) => {
                " because the system ended it, most likely because it ran out of memory; start a new task in the same workspace, or give this environment more memory"
            }
            Self::Ended(Some(StartCause::History)) => {
                " because the task's history is too long for it; start a new task in the same workspace"
            }
            Self::Ended(None) => ", so it was not restarted; send a message to resume",
            Self::NotCreated => {
                ", so it was not restarted; send a message to resume (if it keeps happening, the host's storage may be full)"
            }
        }
    }
}

impl SandboxManager {
    /// Whether a running sandbox without an address is given more time ([`OFF_NETWORK_WAIT`]); each side of it is logged once.
    fn may_come_back(id: &ConversationId, idle: &mut super::idle::Idle) -> bool {
        let (first, off) = idle.off_network();
        if first {
            tracing::warn!(conversation_id = %id, wait_seconds = OFF_NETWORK_WAIT.as_secs(),
                "a running sandbox has no address on its network; it counts as lost unless it is back in time");
        }
        let more = off < OFF_NETWORK_WAIT;
        if !more && !idle.losses.pending() {
            tracing::warn!(conversation_id = %id, "a running sandbox stayed off its network: it counts as lost");
        }
        more
    }

    /// Replaces a sandbox that is no longer there, after the delay [`super::losses`] sets, or retires it as failed
    /// past its limit. The run's history is untouched either way: the replacement's runtime resumes from its journal.
    pub(super) async fn recover_missing(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        handle: &SandboxHandle,
        idle: &mut super::idle::Idle,
    ) -> Result<Recovery, GatewayError> {
        let away = match self
            .bounded(async { Ok(self.backend.of(handle.kind)?.address(handle).await) })
            .await?
        {
            Ok(_) => {
                idle.on_network();
                if !self.link_lost(id, idle).await? {
                    return Ok(Recovery::Present);
                }
                false
            }
            Err(SandboxError::NotFound) => false,
            Err(SandboxError::OffNetwork) => Self::may_come_back(id, idle),
            // A daemon outage is not evidence that the container has died.
            Err(_) => return Err(GatewayError::StoreUnavailable),
        };
        // A deleted task's sandbox went with it (its runtime's token went at the delete): it is retired and its slot
        // freed, never replaced or retried (candidate 14a: deleted tasks held every slot while their replacements were
        // retried).
        if self.task_gone(id).await? {
            self.retire(id, slot, super::Teardown::TaskDeleted).await?;
            return Ok(Recovery::Stopped);
        }
        if away {
            // Neither there nor lost: looked at again on the next pass, as while the engine doesn't answer.
            return Err(GatewayError::StoreUnavailable);
        }
        let now = idle.now();
        // A replacement whose create failed (a full disk) is retried on its own schedule, never counted as a new loss.
        if let Some(retry) = idle.losses.create_retry(now) {
            return match retry {
                Retry::In(_) => Ok(Recovery::Waiting),
                Retry::Now => self.try_replacing(id, slot, idle).await,
                Retry::Exhausted => self.stop_after_failed_creates(id, slot, idle).await,
            };
        }
        let lost_now = !idle.losses.pending();
        let next = idle.losses.next(now);
        if lost_now {
            // Read before the record is reset for a replacement: its watchers went with it (GW-I-428).
            let end = crate::watchers::SandboxEnd::Lost;
            let watched = self.watched(id, Some(&handle.id), end).await;
            self.tell_watched(watched);
            self.note_end(id, handle, idle).await;
        }
        if lost_now && !self.cleared(id, slot, handle).await? {
            return Ok(Recovery::Stopped);
        }
        match next {
            Next::Wait(recovery) => {
                if lost_now {
                    self.recovery_notice(id, SandboxState::Destroyed, recovery)?;
                }
                Ok(Recovery::Waiting)
            }
            Next::Stop(recovery) => {
                self.stop_replacing(id, slot, recovery, GivenUp::Ended(idle.losses.why()))
                    .await?;
                Ok(Recovery::Stopped)
            }
            Next::Replace(recovery) => {
                if lost_now {
                    self.recovery_notice(id, SandboxState::Destroyed, recovery)?;
                }
                idle.losses.replaced(now);
                self.try_replacing(id, slot, idle).await
            }
        }
    }

    /// Clears a lost sandbox, and says whether it is gone. A failed cleanup is never the task's failure: the removal is
    /// retried in the background while the task shows it is starting, and nothing starts beside the old instance until it
    /// is gone (GW-I-160).
    async fn cleared(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        handle: &SandboxHandle,
    ) -> Result<bool, GatewayError> {
        let Err(error) = self.clear_lost(slot, handle).await else {
            return Ok(true);
        };
        tracing::warn!(conversation_id = %id, code = error.code(),
            "a lost sandbox's removal failed; retrying it in the background");
        slot.unconfirmed
            .store(true, std::sync::atomic::Ordering::Release);
        self.state_notice(id, SandboxState::Creating)?;
        self.retire_later(id.clone(), slot.clone(), super::teardown::Then::Resume);
        Ok(false)
    }

    /// A replacement that something outside killed before it was ready is the next loss, with its delay: its run is still
    /// open, and nothing else would start one for it (GW-I-702).
    async fn lost_at_start(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        dead: &SandboxHandle,
        idle: &mut super::idle::Idle,
    ) -> Result<Recovery, GatewayError> {
        idle.losses.created();
        let next = idle.losses.next(idle.now());
        self.note_end(id, dead, idle).await;
        if !self.cleared(id, slot, dead).await? {
            return Ok(Recovery::Stopped);
        }
        match next {
            // One due at once is made by the next pass.
            Next::Wait(recovery) | Next::Replace(recovery) => {
                self.recovery_notice(id, SandboxState::Destroyed, recovery)?;
                Ok(Recovery::Waiting)
            }
            Next::Stop(recovery) => {
                self.stop_replacing(id, slot, recovery, GivenUp::Ended(idle.losses.why()))
                    .await?;
                Ok(Recovery::Stopped)
            }
        }
    }

    /// Reads why a lost sandbox ended before the engine forgets it. From the second loss in the window on the task keeps it: the
    /// next start may then take the environment's current image, which may hold the cure (GW-I-644).
    async fn note_end(
        &self,
        id: &ConversationId,
        handle: &SandboxHandle,
        idle: &mut super::idle::Idle,
    ) {
        let ended = self
            .bounded(async { Ok(self.backend.of(handle.kind)?.ended(handle).await) })
            .await
            .unwrap_or_default();
        if let Some(ended) = &ended {
            tracing::warn!(conversation_id = %id, cause = %ended, "a lost sandbox's own end");
        }
        let why = ended.as_ref().and_then(super::worker::known_end);
        idle.losses.ended(why);
        if idle.losses.count() > 0 {
            self.keep_start_failure(id, lost_for(why));
        }
    }

    /// Starts the replacement. One that can't start (a full disk fails its create) leaves a retry and a notice with
    /// its countdown, never neither: the run would hang (the full-disk P0, 3 Oct 2026).
    async fn try_replacing(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        idle: &mut super::idle::Idle,
    ) -> Result<Recovery, GatewayError> {
        let recovery = SandboxRecovery {
            losses: idle.losses.count(),
            retry_in_secs: Some(0),
        };
        match self.replace(id, recovery).await {
            Ok(replacement) => {
                idle.losses.created();
                Ok(Recovery::Replaced(replacement))
            }
            Err(GatewayError::Cancelled) => Err(GatewayError::Cancelled),
            // Only a create that failed (a full disk) is retried, and one killed from outside is the next loss; a runtime that
            // ends by itself at start, a deleted task or a store failure gives up as it did before (candidate 14a). The
            // page then says how often the environment stopped, or an open run read as at work for good (GW-I-702).
            Err(error) if !create_failed(&error) => match slot.killed(&error)? {
                Some(dead) => self.lost_at_start(id, slot, &dead, idle).await,
                None => Err(error),
            },
            Err(error) => {
                let retry = idle.losses.create_failed(idle.now());
                tracing::warn!(conversation_id = %id, code = error.code(), retry = ?retry,
                    "a replacement sandbox couldn't be created; trying again");
                match retry {
                    Retry::In(seconds) => {
                        self.recovery_notice(
                            id,
                            SandboxState::Destroyed,
                            SandboxRecovery {
                                losses: recovery.losses,
                                retry_in_secs: Some(seconds),
                            },
                        )?;
                        Ok(Recovery::Waiting)
                    }
                    // Overran: the next pass tries again at once.
                    Retry::Now => Ok(Recovery::Waiting),
                    Retry::Exhausted => self.stop_after_failed_creates(id, slot, idle).await,
                }
            }
        }
    }

    /// Whether the task is deleted, or purged entirely.
    async fn task_gone(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        let id = crate::conversations::uuid(id)?;
        self.bounded(async {
            Ok(sqlx::query_scalar!(
                "SELECT state <> 'active' AS \"gone!\" FROM conversations WHERE id = $1",
                id
            )
            .fetch_optional(&self.services.pool)
            .await?
            .unwrap_or(true))
        })
        .await
    }

    /// Every retry of the replacement failed: the sandbox is retired as failed and the owner told, with a retryable
    /// code, that their next message resumes the run.
    async fn stop_after_failed_creates(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        idle: &mut super::idle::Idle,
    ) -> Result<Recovery, GatewayError> {
        idle.losses.created();
        let recovery = SandboxRecovery {
            losses: idle.losses.count(),
            retry_in_secs: None,
        };
        self.stop_replacing(id, slot, recovery, GivenUp::NotCreated)
            .await?;
        Ok(Recovery::Stopped)
    }

    /// Forgets a lost instance: its token, whatever the engine still holds of it, and the slot's handle.
    async fn clear_lost(
        &self,
        slot: &Arc<Slot>,
        handle: &SandboxHandle,
    ) -> Result<(), GatewayError> {
        let _permit = self
            .bounded(async {
                slot.lifecycle
                    .acquire()
                    .await
                    .map_err(|_| GatewayError::Cancelled)
            })
            .await?;
        super::teardown_begun(&handle.conversation_id, super::Teardown::Lost);
        slot.ends(super::Teardown::Lost);
        self.services.tokens.revoke(&handle.id.parse()?).await?;
        self.backend
            .of(handle.kind)?
            .destroy(handle)
            .await
            .map_err(failure("destroy"))?;
        slot.goes_on();
        *slot
            .handle
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)? = None;
        Ok(())
    }

    async fn replace(
        self: &Arc<Self>,
        id: &ConversationId,
        recovery: SandboxRecovery,
    ) -> Result<SandboxHandle, GatewayError> {
        // A watcher whose start was stored since the loss was noticed ended with the lost sandbox too (GW-I-541). No
        // sandbox is named: these are told beside those told at the loss.
        let watched = self
            .watched(id, None, crate::watchers::SandboxEnd::Lost)
            .await;
        self.tell_watched(watched);
        self.starts_anew(id).await?;
        // Else the message settled just now waited out the lost sandbox's answer first, for three `io_timeout`s.
        let slot = self.slot(id)?;
        slot.busy.store(false, std::sync::atomic::Ordering::Release);
        slot.turns.forget();
        self.recovery_notice(
            id,
            SandboxState::Creating,
            SandboxRecovery {
                retry_in_secs: None,
                ..recovery
            },
        )?;
        let began = tokio::time::Instant::now();
        let mut replacement = self.ensure_for(id, super::Create::Replacement).await?;
        let mut retried = false;
        loop {
            let ready = self
                .backend
                .of(replacement.kind)?
                .wait_ready(
                    &replacement,
                    self.services.links.as_ref(),
                    self.config.sandbox.ready(),
                    self.services.cancel.clone(),
                )
                .await;
            match ready {
                Ok(()) => return Ok(replacement),
                // Mid-task too, nothing is lost before the runtime registers: the replacement is started once more.
                Err(SandboxError::HostDied) if self.may_start_again(began, retried) => {
                    retried = true;
                    let slot = self.slot(id)?;
                    replacement = self.start_again(id, &slot, &replacement).await?;
                }
                Err(error) => return Err(failure("start")(error)),
            }
        }
    }

    /// Whether a start whose VM host died before its runtime registered may be made once more: the first death, within
    /// `create_budget_seconds` of the start (SBX-F-038, GW-I-227).
    pub(super) fn may_start_again(&self, began: tokio::time::Instant, retried: bool) -> bool {
        !retried && began.elapsed() < self.config.sandbox.create_budget()
    }

    /// Clears a start whose VM host died before its runtime registered and starts the sandbox again.
    pub(super) async fn start_again(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        dead: &SandboxHandle,
    ) -> Result<SandboxHandle, GatewayError> {
        tracing::warn!(conversation_id = %id, "the VM host died before its runtime registered; starting it once more");
        self.clear_lost(slot, dead).await?;
        self.reset_record(crate::conversations::uuid(id)?).await?;
        // A new sandbox: no age to take over, and no turn among the overdue to hold.
        slot.adopted
            .store(false, std::sync::atomic::Ordering::Release);
        self.overdue()?.done(id);
        self.ensure_for(id, super::Create::StartAgain).await
    }

    /// Past the limit: the sandbox is retired as failed and the owner told, with a retryable code, that their next
    /// message resumes the run.
    async fn stop_replacing(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        recovery: SandboxRecovery,
        given_up: GivenUp,
    ) -> Result<(), GatewayError> {
        let cause = given_up.cause();
        // Before the retirement: a page then reads the messages that weren't sent.
        self.keep_start_failure(id, lost_for(cause));
        tracing::warn!(conversation_id = %id, losses = recovery.losses, why = ?cause,
            "sandbox stopped unexpectedly too often; not replacing it until the owner resumes");
        self.services.telemetry.sandbox_retired("repeated_loss");
        self.mark_closing(id).await?;
        self.retire(id, slot, super::Teardown::RepeatedLoss).await?;
        self.services.events.control(
            id,
            ServerFrame::Error {
                seq: None,
                code: ErrorCode::SandboxFailed,
                message: format!(
                    "this task's sandbox stopped {} times in a few minutes{}",
                    recovery.losses,
                    given_up.words()
                ),
                retryable: cause != Some(StartCause::History),
                target: None,
                cause,
            },
        )?;
        // A team's helper: its lead is told at once, since its unfinished run still reads as at work (GW-I-254).
        let conversation = crate::conversations::uuid(id)?;
        let pool = self.services.pool.clone();
        if let Err(error) = self
            .bounded(crate::teams::member_state::sandbox_failed(
                &pool,
                conversation,
                recovery.losses,
            ))
            .await
        {
            tracing::warn!(conversation_id = %id, code = error.code(), "the lead wasn't told its helper's sandbox failed");
        }
        self.recovery_notice(id, SandboxState::Failed, recovery)
    }

    pub(super) fn recovery_notice(
        &self,
        id: &ConversationId,
        state: SandboxState,
        recovery: SandboxRecovery,
    ) -> Result<(), GatewayError> {
        self.notice(
            id,
            SandboxSummary {
                recovery: Some(recovery),
                ..SandboxSummary::new(self.sandbox_backend(id), state)
            },
        )
    }

    pub(super) fn state_notice(
        &self,
        id: &ConversationId,
        state: SandboxState,
    ) -> Result<(), GatewayError> {
        self.notice(id, SandboxSummary::new(self.sandbox_backend(id), state))
    }

    fn notice(&self, id: &ConversationId, sandbox: SandboxSummary) -> Result<(), GatewayError> {
        self.services.events.control(
            id,
            ServerFrame::SessionReady {
                conversation_id: id.clone(),
                resumed: true,
                sandbox,
                queue: None,
            },
        )
    }
    /// Reconciles labelled backend inventory with durable records, then resumes accepted work.
    /// Call during startup, before accepting HTTP traffic.
    ///
    /// # Errors
    /// Fails closed if inventory, cleanup or revocation cannot be confirmed.
    pub async fn reconcile(self: &Arc<Self>) -> Result<(), GatewayError> {
        // No create runs yet: a token reservation left now is an interrupted create's, and would fail its
        // conversation's next start until it expired (GW-I-252).
        let cleared = self.services.tokens.clear_reservations().await?;
        if cleared > 0 {
            tracing::info!(
                count = cleared,
                "runtime token reservations of interrupted creates cleared"
            );
        }
        // Networks first: a sandbox retired here is then found missing below, reset and resumed.
        Box::pin(self.reconcile_networks()).await?;
        let records=self.bounded(async {
            sqlx::query_as!(Record,"SELECT s.conversation_id,s.sandbox_id,s.phase,c.backend FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id ORDER BY s.conversation_id LIMIT 4097").fetch_all(&self.services.pool).await.map_err(GatewayError::from)
        }).await?;
        if records.len() > 4096 {
            return Err(GatewayError::Busy);
        }
        let (live, unlisted) = self.live_inventory(&records).await?;
        // The sandboxes that run first: each keeps its place, whatever `max_live` says now, and the rest goes to the
        // records whose sandbox is gone while there is any (GW-I-478).
        let (known, gone): (Vec<_>, Vec<_>) = records
            .into_iter()
            .map(|record| (found(&record, &live, &unlisted), record))
            .partition(|(found, _)| !matches!(found, Found::Gone));
        // Before the overdue are read: a Desktop held at the stop isn't one of them.
        self.restart_held_at_the_stop().await?;
        self.line_up_overdue(&known).await?;
        for (found, record) in known.into_iter().chain(gone) {
            self.reconcile_record(found, &record).await?;
        }
        // Answers-024 Q2: an interrupted run is derived from the store, never a stored status.
        for id in self.services.events.interrupted_without_sandbox().await? {
            self.state_notice(&id, SandboxState::Creating)?;
            match self.schedule(&id) {
                // No place left: it waits in the line, and the gateway starts all the same. More open runs than places
                // used to end every start (GW-I-478).
                Err(GatewayError::Busy) => self.stands_in_line(&id, None),
                scheduled => scheduled?,
            }
        }
        Ok(())
    }

    /// The sandboxes that run past their lifetime with a run going: they stand in a line before any worker starts, oldest
    /// first by the database's clock. An idle one doesn't, and goes at once; one whose watcher runs stays (GW-I-605).
    async fn line_up_overdue(&self, known: &[(Found, Record)]) -> Result<(), GatewayError> {
        let lifetime = self.services.settings.current().limits.max_lifetime_seconds;
        let rows = self
            .bounded(async {
                Ok(sqlx::query!(
                    "SELECT s.conversation_id,COALESCE((SELECT e.lifecycle FROM events e WHERE e.conversation_id=s.conversation_id AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1) IN ('run.started','run.resumed'),false) AS \"working!\" FROM sandbox_instances s WHERE s.started_at<=CURRENT_TIMESTAMP-make_interval(secs=>COALESCE(s.max_lifetime_seconds,$1)::float8) ORDER BY s.started_at,s.conversation_id",
                    i32::try_from(lifetime).map_err(|_| GatewayError::StoreUnavailable)?
                )
                .fetch_all(&self.services.pool)
                .await?)
            })
            .await?;
        let mut line = Vec::new();
        for row in rows {
            let runs = known.iter().any(|(found, record)| {
                record.conversation_id == row.conversation_id && matches!(found, Found::Running(_))
            });
            if runs
                && row.working
                && !crate::watchers::watching(&self.services.pool, row.conversation_id).await?
            {
                line.push(
                    row.conversation_id
                        .to_string()
                        .parse()
                        .map_err(|_| GatewayError::StoreUnavailable)?,
                );
            }
        }
        if !line.is_empty() {
            tracing::info!(
                count = line.len(),
                "sandboxes at work are past their lifetime; they are replaced one at a time"
            );
        }
        self.overdue()?.line_up(line);
        Ok(())
    }

    /// The Desktops whose screen a person held when the gateway stopped (the latest of their Take overs has no hand-back
    /// yet; the start records one later, [`crate::screen::hand_back_at_start`]) count their lifetime from this start, in
    /// their records: the stop ended the Take over, as it ended the page's connection, and the Desktop stays for the
    /// person to take over again (ADR-0039 section 6), also across a later restart that finds it handed back (GW-I-524,
    /// GW-I-543). Its runtime's credential keeps its time, so the host keys CA it gets is the same.
    async fn restart_held_at_the_stop(&self) -> Result<(), GatewayError> {
        let restarted = self
            .bounded(async {
                Ok(sqlx::query!(
                    "UPDATE sandbox_instances s SET started_at=CURRENT_TIMESTAMP WHERE (SELECT n.kind FROM screen_notices n WHERE n.conversation_id=s.conversation_id AND n.kind IN ('screen.taken_over','screen.handed_back') ORDER BY n.at DESC,n.id DESC LIMIT 1)='screen.taken_over'"
                )
                .execute(&self.services.pool)
                .await?
                .rows_affected())
            })
            .await?;
        if restarted > 0 {
            tracing::info!(
                count = restarted,
                "Desktops held at the stop count their lifetime from this start"
            );
        }
        Ok(())
    }

    pub(super) fn overdue(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, super::overdue::Overdue>, GatewayError> {
        self.overdue
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)
    }

    /// One record at the start, by what became of its sandbox.
    async fn reconcile_record(
        self: &Arc<Self>,
        found: Found,
        record: &Record,
    ) -> Result<(), GatewayError> {
        let id: ConversationId = record
            .conversation_id
            .to_string()
            .parse()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        let sandbox = record.sandbox_id.as_deref();
        let (slot, handle) = match found {
            Found::EngineAway => {
                tracing::warn!(conversation_id = %id, "a microVM sandbox's engine is unavailable: its record is kept");
                return Ok(());
            }
            Found::Retiring => return self.finish_retirement(&id, sandbox).await,
            Found::Running(handle) => {
                let slot = self.slot_of_running(&id)?;
                // Its worker takes the sandbox's age from its record (a Desktop held at the stop: from this start).
                slot.adopted
                    .store(true, std::sync::atomic::Ordering::Release);
                (slot, Some(handle))
            }
            Found::Gone => {
                // Gone across the restart: its running watchers went with it (GW-I-428).
                let end = crate::watchers::SandboxEnd::Restart;
                let watched = self.watched(&id, sandbox, end).await;
                self.tell_watched(watched);
                self.revoke_record(sandbox).await?;
                let slot = match self.slot(&id) {
                    Err(GatewayError::Busy) => return self.give_up_record(&id).await,
                    slot => slot?,
                };
                self.starts_anew(&id).await?;
                (slot, None)
            }
        };
        if let Some(backend) = crate::workspaces::backend::parse(&record.backend) {
            slot.learn_backend(backend);
        }
        if handle.is_none() {
            self.state_notice(&id, SandboxState::Creating)?;
        }
        *slot
            .handle
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)? = handle;
        self.schedule(&id)
    }

    /// A record without a sandbox that finds no place: only the record goes. The task's open run waits in the line, its
    /// messages in the queue they are stored in; an idle task gets its sandbox with its next message.
    async fn give_up_record(&self, id: &ConversationId) -> Result<(), GatewayError> {
        tracing::info!(conversation_id = %id, "a sandbox gone across the restart found no place; its task waits for one");
        self.stands_in_line(id, None);
        self.state_notice(id, SandboxState::Destroyed)?;
        self.forget(id, Ending::GoesOn).await
    }

    /// Completes a retirement a restart interrupted; its queued actions fail visibly, never silently. Unless it was a
    /// hand-over's: another task on the workspace has a turn queued, and this task's turns were waiting their turn
    /// behind it, so they stay queued for the admission pass, which serves the workspace's turns in order (GW-I-263).
    async fn finish_retirement(
        &self,
        id: &ConversationId,
        sandbox: Option<&str>,
    ) -> Result<(), GatewayError> {
        self.revoke_record(sandbox).await?;
        let conversation = crate::conversations::uuid(id)?;
        let handed_over = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                super::lease::others_queued(&mut connection, conversation).await
            })
            .await?;
        if handed_over {
            // Not this task's worker: its start would skip the turn order, which only the admission pass keeps
            // (GW-I-258).
            self.forget(id, Ending::GoesOn).await?;
            self.nudge_admission();
            return Ok(());
        }
        let cause = GatewayError::Sandbox {
            stage: "retirement",
            cause: "interrupted by a gateway restart",
        };
        let routes = self.fail_actions(id, &cause).await?;
        if !routes.is_empty() {
            self.report_failure(id, &routes, &cause).await?;
        }
        self.forget(id, Ending::Fails).await
    }

    async fn revoke_record(&self, sandbox: Option<&str>) -> Result<(), GatewayError> {
        if let Some(sandbox) = sandbox {
            self.services.tokens.revoke(&sandbox.parse()?).await?;
        }
        Ok(())
    }
    /// Whether a sandbox its record names is there at the start. One without its network counts as lost and never keeps the
    /// gateway from starting (GW-I-572); an engine that doesn't answer does.
    async fn there(&self, handle: &SandboxHandle) -> Result<bool, GatewayError> {
        match self.backend.of(handle.kind)?.address(handle).await {
            Ok(_) => Ok(true),
            Err(SandboxError::NotFound) => Ok(false),
            Err(SandboxError::OffNetwork) => {
                tracing::warn!(conversation_id = %handle.conversation_id,
                    "a running sandbox has no address on its network at the start: it counts as lost");
                Ok(false)
            }
            Err(error) => Err(failure("inventory")(error)),
        }
    }

    /// The sandboxes kept at start: this instance's live ones its records name; every other listed one goes. Also the
    /// kinds that couldn't be listed (microVMs beside Docker whose engine is unavailable).
    async fn live_inventory(
        &self,
        records: &[Record],
    ) -> Result<(Vec<SandboxHandle>, Vec<tqa_sandbox::BackendKind>), GatewayError> {
        let listed = self.backend.listing().await.map_err(failure("inventory"))?;
        let (inventory, unlisted) = (listed.handles, listed.unlisted);
        let mut live = Vec::with_capacity(inventory.len());
        for handle in inventory {
            let owned = records.iter().any(|record| {
                record.conversation_id.to_string() == handle.conversation_id.as_str()
                    && record.sandbox_id.as_deref() == Some(&handle.id)
                    && record.phase == "live"
            });
            let running = owned && self.there(&handle).await?;
            if running {
                live.push(handle);
                continue;
            }
            super::teardown_begun(&handle.conversation_id, super::Teardown::Reconcile);
            self.services.tokens.revoke(&handle.id.parse()?).await?;
            self.backend
                .of(handle.kind)?
                .destroy(&handle)
                .await
                .map_err(failure("destroy"))?;
            if owned {
                self.state_notice(&handle.conversation_id, SandboxState::Destroyed)?;
            }
        }
        Ok((live, unlisted))
    }
}

/// Whether a replacement failed at its create, the one failure that is retried (GW-I-208): the backend couldn't make
/// the sandbox (a full disk, an engine past its create bound). Anything else is not a create's to retry.
pub(super) fn create_failed(error: &GatewayError) -> bool {
    matches!(
        error,
        GatewayError::Sandbox {
            stage: "create",
            ..
        }
    )
}
