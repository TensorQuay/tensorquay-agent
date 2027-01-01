use super::idle::Lifetime;
use super::{SandboxManager, Slot, failure};
use crate::GatewayError;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tqa_types::ConversationId;

/// What the task of a sandbox ended for `why` is told if watchers ran in it, so that its agent starts them again: an end
/// after which the task can go on. Not its person's own Stop, a delete, or a person who may no longer work there; the
/// lifetime, a loss, the quota and a start without the sandbox are told where they are found.
const fn watchers_told(why: super::Teardown) -> Option<crate::watchers::SandboxEnd> {
    use super::Teardown;
    use crate::watchers::SandboxEnd;
    match why {
        // A watcher whose start was still on its way as the sandbox was marked ends with it (GW-I-606). So does one
        // whose task's tools changed (GW-I-482).
        Teardown::HandOver | Teardown::Eviction | Teardown::RuntimeUpdate => Some(SandboxEnd::Lost),
        Teardown::Administrator => Some(SandboxEnd::Administrator),
        Teardown::EnvironmentSwitch => Some(SandboxEnd::Environment),
        // No `_` here: a new kind of end compiles only once somebody has decided what its watchers' task is told.
        Teardown::WorkspaceDeleted // its files are gone
        | Teardown::TaskDeleted // nobody is left to tell
        | Teardown::WorkspaceAccess // its person may no longer work there
        | Teardown::PersonOff // its person is switched off
        | Teardown::TeamStopped // it never had a turn, so no watcher
        | Teardown::StartFailed // it never ran
        | Teardown::Stray // no task's any more
        | Teardown::Idle // a running watcher keeps it from being idle
        | Teardown::Lifetime // told where the lifetime ends it
        | Teardown::LifetimeBusy // the same
        | Teardown::Lost // told as the loss is noticed
        | Teardown::RepeatedLoss // told at each loss before
        | Teardown::Reconcile // told at the gateway's start
        | Teardown::Quota // told where the quota ends it
        | Teardown::Unconfirmed // decided when its destroy was first asked
        | Teardown::Retry // the same
        | Teardown::Refused => None, // not told yet: its runtime is too old, or its engine is gone
    }
}

impl SandboxManager {
    pub(crate) fn schedule(self: &Arc<Self>, id: &ConversationId) -> Result<(), GatewayError> {
        let slot = self.slot(id)?;
        slot.notify.notify_one();
        if !slot.running.swap(true, Ordering::AcqRel) {
            let manager = self.clone();
            let id = id.clone();
            self.services.tasks.spawn(manager.supervise(id, slot));
        }
        Ok(())
    }

    /// [`Self::schedule`] for a task whose message is stored: a full slot table leaves its work queued for admission,
    /// never a 429 for work the gateway kept, which a retry would send twice (PERF-020 on c16). `admit` holds a new
    /// sandbox's slot, so only an existing record whose slot is gone gets here.
    ///
    /// # Errors
    /// As [`Self::schedule`], except `429 busy`.
    pub(crate) fn schedule_admitted(
        self: &Arc<Self>,
        id: &ConversationId,
    ) -> Result<(), GatewayError> {
        match self.schedule(id) {
            Err(GatewayError::Busy) => {
                tracing::error!(conversation_id = %id, "an admitted task found the slot table full; its work stays queued");
                self.nudge_admission();
                Ok(())
            }
            result => result,
        }
    }

    async fn supervise(self: Arc<Self>, id: ConversationId, slot: Arc<Slot>) {
        let since = self.leaves_the_line(&id);
        let outcome = self.run(&id, &slot).await;
        let outcome = self.refused_or(&id, &slot, outcome).await;
        let waits = matches!(outcome, Err(GatewayError::Busy));
        if waits {
            // Waiting for a slot, or for the retiring owner to leave: its messages stay queued, and a run of its own
            // that is still open waits in the same line (GW-I-478), where it stood before if it stood there.
            self.stands_in_line(&id, since);
        } else if let Err(error) = outcome
            && !self.services.cancel.is_cancelled()
            && self.failed(&id, &slot, &error).await.is_err()
        {
            // The teardown failed too (an engine refusing destroys, as in the third 24 h soak, where a deleted task's
            // sandbox outlived it): retried in the background, so a task's sandbox never waits on a restart to go.
            tracing::warn!(
                conversation_id = %id,
                "sandbox failure cleanup is incomplete; its teardown is retried in the background"
            );
            self.retire_later(id.clone(), slot.clone(), super::teardown::Then::Idle);
        }
        slot.running.store(false, Ordering::Release);
        if waits {
            // Only now: a pass that found the worker still marked as running would start none.
            self.nudge_admission();
        }
    }

    async fn run(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
    ) -> Result<(), GatewayError> {
        if slot.unconfirmed.load(Ordering::Acquire) {
            return self.teardown_first(id, slot).await;
        }
        slot.stops.store(0, Ordering::Release);
        // One that fails ends the worker, also for a run that is still open: whoever asked for it is told, and a turn that
        // waited is told as not sent. Counted as one more stop it went on for good: each worker counts anew, and the turn
        // that still waited started the next one (GW-I-702).
        let mut handle = self.start(id, slot).await?;
        if !slot.adopted.load(Ordering::Acquire) {
            self.overdue()?.done(id);
        }
        let mut idle = super::idle::Idle::new(self.services.idle_clock.clone());
        let mut timer = tokio::time::interval(Duration::from_millis(250));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let pass = self.work_pass(id, slot, &mut handle, &mut idle).await;
            match pass {
                Ok(true) => return Ok(()),
                Ok(false)
                | Err(
                    GatewayError::StoreUnavailable
                    | GatewayError::Timeout
                    | GatewayError::Conflict("sandbox_not_ready"),
                ) => (),
                Err(error) => {
                    // Told only with the failure it belongs to: a store that failed for a moment ends no worker.
                    slot.stops
                        .store(idle.losses.unstarted().unwrap_or(0), Ordering::Release);
                    return Err(error);
                }
            }
            tokio::select! {biased;
                ()=self.services.cancel.cancelled()=>return Err(GatewayError::Cancelled),
                ()=slot.notify.notified()=>(),
                _=timer.tick()=>(),
                ()=self.services.idle_clock.changed()=>(),
            }
        }
    }

    /// The sandbox, started and its runtime registered (or a switch or a refusal to act on at once). A VM host that died
    /// before its runtime registered is started once more within the create budget: a setup step's crash loses no task
    /// state, so a person doesn't see a failed start for it. A second death in a row fails the start, as before
    /// (SBX-F-038).
    async fn start(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
    ) -> Result<tqa_sandbox::SandboxHandle, GatewayError> {
        let began = tokio::time::Instant::now();
        let mut handle = self.ensure(id).await?;
        let mut retried = false;
        loop {
            match self.until_ready(slot, &handle).await {
                Ok(()) => return Ok(handle),
                Err(tqa_sandbox::SandboxError::HostDied)
                    if self.may_start_again(began, retried) =>
                {
                    retried = true;
                    handle = self.start_again(id, slot, &handle).await?;
                }
                Err(error) => return Err(failure("start")(error)),
            }
        }
    }

    /// Waits for the sandbox's runtime to register. A switch or a refused runtime retires a sandbox that is still
    /// starting at once: the first pass acts on it, instead of waiting out the readiness bound (and then failing the
    /// queued work as a start failure).
    async fn until_ready(
        &self,
        slot: &Arc<Slot>,
        handle: &tqa_sandbox::SandboxHandle,
    ) -> Result<(), tqa_sandbox::SandboxError> {
        let engine = self.backend.of(handle.kind).map_err(|_| {
            tqa_sandbox::SandboxError::Preflight("the sandbox's backend doesn't run here")
        })?;
        let ready = engine.wait_ready(
            handle,
            self.services.links.as_ref(),
            self.config.sandbox.ready(),
            self.services.cancel.clone(),
        );
        tokio::pin!(ready);
        loop {
            tokio::select! {biased;
                result=&mut ready=>return result,
                ()=slot.notify.notified()=>{
                    if slot.is_asked(&handle.id) || slot.refused.load(Ordering::Acquire) != 0 {return Ok(());}
                }
            }
        }
    }

    async fn work_pass(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        handle: &mut tqa_sandbox::SandboxHandle,
        idle: &mut super::idle::Idle,
    ) -> Result<bool, GatewayError> {
        if self.goes_as_asked(id, slot, handle).await? {
            return Ok(true);
        }
        if let Some(refused) = super::Refused::take(&slot.refused) {
            self.retire_refused(id, slot, refused).await?;
            return Ok(true);
        }
        match self.recover_missing(id, slot, handle, idle).await? {
            super::recovery::Recovery::Present => {}
            super::recovery::Recovery::Replaced(replacement) => {
                *handle = replacement;
                idle.started_now();
                slot.adopted.store(false, Ordering::Release);
                self.overdue()?.done(id);
            }
            super::recovery::Recovery::Waiting => {
                // This pass ends before the question below: a lost sandbox waits for a replacement that may never come.
                self.refuse_unless_may_run(id).await?;
                return Ok(false);
            }
            super::recovery::Recovery::Stopped => return Ok(true),
        }
        self.take_age(id, slot, idle).await?;
        // Past the lifetime too, so a message sent but never taken can't keep the sandbox from its retirement.
        self.take_back_held(id, slot).await?;
        // A sandbox past its lifetime takes no new work: queued actions wait for its replacement. Boxed: holding and joining
        // make this future large (clippy::large_futures).
        if !idle.past_lifetime() && Box::pin(self.deliver_held(id, slot)).await? {
            // Its runtime may never hear of the delete, so the sandbox isn't left to end itself (GW-I-577).
            self.retire(id, slot, super::Teardown::TaskDeleted).await?;
            return Ok(true);
        }
        let activity = self.observe_activity(id, idle).await?;
        // Asked each pass, so a stop that got lost heals itself (GW-I-461).
        if let Some(why) = activity.refused {
            return Err(why.refusal());
        }
        // On Docker a running workspace is measured, and its run stopped past the quota plus a margin.
        if self.live_quota(id, slot, idle).await? {
            return Ok(true);
        }
        // No rule of the gateway's own ends a Take over (ADR-0039 section 6, amended 18 Dec 2026): while a person holds
        // the screen, neither the lifetime below nor the idle time after it retires the sandbox (GW-I-498).
        idle.held(crate::screen::taken_over(id));
        self.keep_lease(id, idle).await?;
        // Nor does one end a sandbox whose watcher runs (ADR-0042 section 5, GW-I-605). That watcher's start may lie pages
        // back in a journal still being read: `mark_past_lifetime` refuses until it is read to its end.
        match idle.lifetime(activity.timers.max_lifetime) {
            Lifetime::Within => {}
            Lifetime::Grace => return Ok(false),
            // A turn its runtime took and hasn't started a run for keeps the sandbox: retired now, it is stranded.
            Lifetime::Retire if self.stays_for_a_turn(id, slot).await? => return Ok(false),
            // What waits, waits for its replacement (a message sent during a Take over, say), so it never keeps it.
            Lifetime::Retire => {
                if self.mark_past_lifetime(id, idle).await? {
                    self.lifetime_reached(id, "idle");
                    let end = crate::watchers::SandboxEnd::Lifetime;
                    let watched = self.watched(id, Some(&handle.id), end).await;
                    self.retire(id, slot, super::Teardown::Lifetime).await?;
                    self.tell_watched(watched);
                    self.after_retirement(id).await?;
                    return Ok(true);
                }
                return Ok(false);
            }
            // Taken over since the pass looked: its person comes first, and the next pass sees it held.
            Lifetime::RetireBusy if !self.mark_unless_held(id).await? => return Ok(false),
            Lifetime::RetireBusy => {
                self.lifetime_reached(id, "busy");
                let end = crate::watchers::SandboxEnd::Lifetime;
                let watched = self.watched(id, Some(&handle.id), end).await;
                let retired = self.retire(id, slot, super::Teardown::LifetimeBusy).await;
                // Its watchers end with it either way: retired now or retried in the background.
                self.tell_watched(watched);
                self.state_notice(id, tqa_types::SandboxState::Destroyed)?;
                match retired {
                    // The run is still active: a replacement starts now, and its runtime resumes the run from the journal.
                    Ok(()) => self.schedule(id)?,
                    // A slow engine may still remove it: retried in the background, and the run resumes after that.
                    Err(error) => {
                        tracing::warn!(conversation_id = %id, code = error.code(),
                            "a busy sandbox's teardown failed at its lifetime; retrying it in the background");
                        self.retire_later(id.clone(), slot.clone(), super::teardown::Then::Resume);
                    }
                }
                return Ok(true);
            }
        }
        // A pinned sandbox is kept through idle up to its lifetime (keep-alive pin); the lifetime is checked above. So
        // is one whose task keeps a desktop sign-in (ADR-0039 section 6, amended for 18.0): the sign-in lives in the
        // sandbox, and a person's pause between messages must not end it. One whose watcher runs is kept past both
        // (ADR-0042): neither check counts any time while it does. So is a Desktop whose screen a person holds (Take over): its idle
        // time counts from the hand-back (GW-I-498).
        let due = !activity.pinned && !activity.keep_sign_in && idle.expired(activity.timers.idle);
        if due && self.mark_idle(id, idle).await? {
            self.retire(id, slot, super::Teardown::Idle).await?;
            self.after_retirement(id).await?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Retires `handle`'s sandbox if it was asked to go, and says whether it did.
    async fn goes_as_asked(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        handle: &tqa_sandbox::SandboxHandle,
    ) -> Result<bool, GatewayError> {
        let Some(ask) = slot.take_ask() else {
            return Ok(false);
        };
        if ask.is_for(&handle.id) {
            return self.retire_switched(id, slot, &handle.id, ask.reason).await;
        }
        // It was for the one this sandbox replaced: an eviction it was may be another's now (GW-I-593).
        self.admission.release_eviction(id);
        self.nudge_admission();
        Ok(false)
    }

    /// While a person holds the screen, the workspace's lease stays this task's: no run sends heartbeats then, and with
    /// a lapsed lease the task was taken for dead at the hand-back, its waiting message with it (GW-I-499).
    async fn keep_lease(
        &self,
        id: &ConversationId,
        idle: &mut super::idle::Idle,
    ) -> Result<(), GatewayError> {
        let (now, ttl) = (
            tokio::time::Instant::now(),
            self.config.workspaces.lease_ttl,
        );
        if !idle.renews_lease(now, ttl) {
            return Ok(());
        }
        let conversation = crate::conversations::uuid(id)?;
        match self
            .bounded(super::lease::extend(&self.services.pool, conversation, ttl))
            .await
        {
            Ok(()) => idle.lease_renewed(now),
            // It never stops the worker, and the Desktop with it: the next pass tries again, and meanwhile the held
            // screen alone keeps the workspace.
            Err(error) => tracing::warn!(conversation_id = %id, code = error.code(),
                "the workspace lease of a Desktop taken over wasn't renewed; trying again"),
        }
        Ok(())
    }

    /// A sandbox whose destroy was never confirmed is removed before anything else: once it is gone, a new worker
    /// starts the conversation's sandbox; while it is not, the queued work fails visibly and nothing starts beside it.
    async fn teardown_first(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
    ) -> Result<(), GatewayError> {
        match self.retire(id, slot, super::Teardown::Unconfirmed).await {
            Ok(()) => {
                self.state_notice(id, tqa_types::SandboxState::Destroyed)?;
                self.schedule(id)
            }
            Err(error) => {
                tracing::warn!(conversation_id = %id, code = error.code(),
                    "the old sandbox still could not be removed; nothing new starts beside it");
                let routes = self.fail_actions(id, &error).await?;
                self.report_failure(id, &routes, &error).await
            }
        }
    }

    /// Whether a hand-over or an eviction asked of this sandbox waits instead: a turn its runtime took and hasn't
    /// started a run for would be stranded with the sandbox, as nothing sends it again (a live check before 17.0,
    /// GW-I-309). The admission asks again once the run has ended; an eviction it was counting on is released so
    /// another can go.
    async fn gives_way_later(
        self: &Arc<Self>,
        id: &ConversationId,
        reason: super::Teardown,
    ) -> Result<bool, GatewayError> {
        if !matches!(
            reason,
            super::Teardown::HandOver | super::Teardown::Eviction
        ) || !self.turn_in_flight(id).await?
        {
            return Ok(false);
        }
        // A holder whose lease ran out is taken as dead (no heartbeats): its hand-over goes (GW-I-031).
        if reason == super::Teardown::HandOver && self.lease_expired(id).await? {
            return Ok(false);
        }
        self.admission.release_eviction(id);
        tracing::info!(conversation_id = %id, reason = reason.as_str(),
            "a retirement waits: the task's turn was taken and its run hasn't started");
        Ok(true)
    }

    /// Whether `id`'s workspace lease, when it holds it, has run out.
    async fn lease_expired(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        self.bounded(async {
            Ok(sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM workspaces w JOIN conversations c ON c.workspace_id = w.id \
                 WHERE c.id = $1 AND w.lease_conversation_id = c.id \
                 AND COALESCE(w.lease_expires_at <= CURRENT_TIMESTAMP, true)) AS \"expired!\"",
                conversation
            )
            .fetch_one(&self.services.pool)
            .await?)
        })
        .await
    }

    /// Whether a sandbox at its lifetime stays for a turn in flight: not once its link is gone for good, as what it was
    /// half given then goes to the next sandbox (GW-I-559).
    async fn stays_for_a_turn(
        &self,
        id: &ConversationId,
        slot: &Slot,
    ) -> Result<bool, GatewayError> {
        Ok(!slot.turns.link_gone(self.config.io_timeout() * 3) && self.turn_in_flight(id).await?)
    }

    /// Whether `id` has a turn in flight that its sandbox must stay for (`lease::turn_in_flight`).
    async fn turn_in_flight(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        self.bounded(async {
            let mut connection = self.services.pool.acquire().await?;
            super::lease::turn_in_flight(
                &mut connection,
                conversation,
                self.config.io_timeout() * 3,
            )
            .await
        })
        .await
    }

    /// One log line and one metric per sandbox retired at its max lifetime (ARCHITECTURE §4.4, rule 1).
    fn lifetime_reached(&self, id: &ConversationId, how: &'static str) {
        tracing::warn!(conversation_id = %id, how, "sandbox reached its max lifetime");
        self.services.telemetry.sandbox_retired("lifetime");
    }

    /// Retires a sandbox whose conversation switched template. An action accepted meanwhile starts a new
    /// sandbox, built from the new template, instead of reaching the old one. Says whether it was: it may give way
    /// later ([`Self::gives_way_later`]), and one picked to make room stays when its person pinned it, or kept its
    /// sign-in, since it was picked (GW-I-556, GW-I-557), and one the gateway closes on its own account stays when a
    /// person took its screen over since (GW-I-503).
    async fn retire_switched(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        sandbox: &str,
        reason: super::Teardown,
    ) -> Result<bool, GatewayError> {
        if self.gives_way_later(id, reason).await? {
            return Ok(false);
        }
        let closes = match reason {
            super::Teardown::Eviction => self.mark_evicted(id).await?,
            super::Teardown::HandOver => self.mark_handed_over(id).await?,
            super::Teardown::RuntimeUpdate => self.mark_unless_held(id).await?,
            _ => {
                self.mark_closing(id).await?;
                true
            }
        };
        if !closes {
            // Admission picks another; this one is no candidate any more, or not while its screen is held.
            self.admission.release_eviction(id);
            self.nudge_admission();
            return Ok(false);
        }
        // Asked again: its access may have ended meanwhile.
        let why = slot
            .take_ask()
            .filter(|ask| ask.sandbox.is_none())
            .map_or(reason, |ask| ask.reason);
        // Its access ended, even if it is back by now: the run ends for good, and none replaces it.
        if matches!(
            why,
            super::Teardown::WorkspaceAccess | super::Teardown::PersonOff
        ) {
            self.end_refused(id, slot, why).await?;
            return Ok(true);
        }
        let watched = match watchers_told(why) {
            Some(end) => self.watched(id, Some(sandbox), end).await,
            None => None,
        };
        let retired = self.retire(id, slot, why).await;
        self.tell_watched(watched);
        if let Err(error) = retired {
            // An evicted sandbox is idle, so its failed destroy is nobody's failure: retried in the background, and
            // released once found gone, instead of a second destroy on the spot and a slot left for a restart. Its
            // eviction is no longer the one in flight, so admission evicts another meanwhile (GW-I-310, a live check
            // before 17.0).
            if why == super::Teardown::Eviction {
                tracing::warn!(conversation_id = %id, code = error.code(),
                    "an evicted sandbox's teardown failed; retrying it in the background");
                self.admission.release_eviction(id);
                self.retire_later(id.clone(), slot.clone(), super::teardown::Then::Idle);
                self.nudge_admission();
                return Ok(true);
            }
            return Err(error);
        }
        self.after_retirement(id).await?;
        Ok(true)
    }

    /// Retires a sandbox refused at the link, without a replacement: one whose runtime is below the protocol floor
    /// (ADR-0026), which a new sandbox from the same image would repeat until the image is updated, or one whose
    /// decision engine is gone (ADR-0013), until an administrator restores it. The task sees the sandbox as failed.
    async fn retire_refused(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        refused: super::Refused,
    ) -> Result<(), GatewayError> {
        self.mark_closing(id).await?;
        // A gone engine fails the queued work here, under this notice. Left queued, it was failed again by the
        // admission pass once the sandbox's record had gone, in the error's own words, and on a busy host that second
        // notice could come first (GW-I-123).
        let routes = if refused == super::Refused::EngineGone {
            self.fail_actions(id, &GatewayError::Conflict("decision_engine_unavailable"))
                .await?
        } else {
            Vec::new()
        };
        self.retire(id, slot, super::Teardown::Refused).await?;
        let (code, message, retryable) = refused.notice();
        // The owner learns why, not only that the sandbox failed (GW-I-087).
        self.services.events.control(
            id,
            tqa_types::ServerFrame::Error {
                seq: None,
                code,
                message: message.into(),
                retryable,
                target: None,
                cause: None,
            },
        )?;
        self.state_notice(id, tqa_types::SandboxState::Failed)?;
        if !routes.is_empty() {
            self.publish_dropped(id).await;
        }
        Ok(())
    }

    /// Clients show a retired sandbox as sleeping. Work accepted while it retired starts a new sandbox now.
    pub(super) async fn after_retirement(
        self: &Arc<Self>,
        id: &ConversationId,
    ) -> Result<(), GatewayError> {
        self.state_notice(id, tqa_types::SandboxState::Destroyed)?;
        if self.has_queued(id).await? {
            self.schedule(id)?;
        } else {
            self.overdue()?.done(id);
        }
        Ok(())
    }

    pub(super) async fn has_queued(&self, id: &ConversationId) -> Result<bool, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let queued = self
            .bounded(async {
                Ok(sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='queued')",
                    conversation
                )
                .fetch_one(&self.services.pool)
                .await?)
            })
            .await?;
        Ok(queued.unwrap_or(false))
    }

    /// The age of a sandbox that the gateway's start found running, read once from its record by the database's clock,
    /// which every gateway shares (ARCHITECTURE §4.4, reaper rule 1): since its start, or since its last watcher ended,
    /// from which its lifetime counts (GW-I-605). Never below 0, should that clock have been set back.
    /// One at work past its lifetime takes it when its turn comes, and works on as if within it until then.
    async fn take_age(
        &self,
        id: &ConversationId,
        slot: &Arc<Slot>,
        idle: &mut super::idle::Idle,
    ) -> Result<(), GatewayError> {
        if !slot.adopted.load(Ordering::Acquire)
            || !self.overdue()?.may_go(id, self.services.idle_clock.now())
        {
            return Ok(());
        }
        let conversation = crate::conversations::uuid(id)?;
        let row = self
            .bounded(async {
                Ok(sqlx::query!(
                    "SELECT EXTRACT(EPOCH FROM CURRENT_TIMESTAMP-GREATEST(s.started_at,(SELECT max(e.created_at) FROM events e WHERE e.conversation_id=s.conversation_id AND e.seq>s.watchers_after AND e.frame->'event'->>'type'='watcher.ended')))::float8 AS \"age!\",s.max_lifetime_seconds,COALESCE((SELECT max(e.seq) FROM events e WHERE e.conversation_id=s.conversation_id),0) AS \"journal!\" FROM sandbox_instances s WHERE s.conversation_id=$1",
                    conversation
                )
                .fetch_one(&self.services.pool)
                .await?)
            })
            .await?;
        let current = self.services.settings.current().limits.max_lifetime_seconds;
        let lifetime = admitted_with(row.max_lifetime_seconds, current);
        let age = Duration::try_from_secs_f64(row.age.max(0.0)).unwrap_or(lifetime);
        let journal = u64::try_from(row.journal).map_err(|_| GatewayError::StoreUnavailable)?;
        idle.adopted(age, lifetime, journal.into());
        slot.adopted.store(false, Ordering::Release);
        Ok(())
    }

    pub(super) async fn observe_activity(
        &self,
        id: &ConversationId,
        idle: &mut super::idle::Idle,
    ) -> Result<Activity, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let row = self
            .bounded(async {
                sqlx::query!(
                    "SELECT s.last_action_at,s.created_at,s.watchers_after,c.pinned,(c.keep_sign_in AND EXISTS (SELECT 1 FROM templates t WHERE t.name=c.template AND 'desktop'=ANY(t.capabilities))) AS \"keep_sign_in!\",s.idle_seconds,s.max_lifetime_seconds,u.disabled_at IS NULL AS \"enabled!\",(w.owner_id=c.owner_id OR EXISTS (SELECT 1 FROM workspace_shares h WHERE h.workspace_id=w.id AND h.user_id=c.owner_id AND h.access='write')) AS \"edits!\" FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id JOIN users u ON u.id=c.owner_id JOIN workspaces w ON w.id=c.workspace_id WHERE s.conversation_id=$1",
                    conversation
                )
                .fetch_one(&self.services.pool)
                .await
                .map_err(GatewayError::from)
            })
            .await?;
        idle.action(row.last_action_at);
        // A watcher journaled before this sandbox started was an earlier one's (ADR-0042, GW-I-537).
        let after =
            u64::try_from(row.watchers_after).map_err(|_| GatewayError::StoreUnavailable)?;
        idle.instance(row.created_at, after.into());
        let frames = self
            .services
            .events
            .read(id, idle.sequence, self.config.limits.page_size)
            .await?;
        for frame in frames {
            idle.observe(&frame)?;
        }
        let current = self.services.settings.current().limits;
        Ok(Activity {
            refused: crate::workspaces::may_run::answer(row.enabled, row.edits),
            pinned: row.pinned,
            keep_sign_in: row.keep_sign_in,
            timers: Timers {
                idle: admitted_with(row.idle_seconds, current.idle_seconds),
                max_lifetime: admitted_with(row.max_lifetime_seconds, current.max_lifetime_seconds),
            },
        })
    }

    async fn failed(
        &self,
        id: &ConversationId,
        slot: &Arc<Slot>,
        cause: &GatewayError,
    ) -> Result<(), GatewayError> {
        self.mark_closing(id).await?;
        if matches!(
            cause,
            GatewayError::Sandbox { .. }
                | GatewayError::SandboxMemory
                | GatewayError::RuntimeExited { .. }
        ) {
            self.keep_start_failure(
                id,
                super::start_failures::Ended {
                    code: failure_code(cause),
                    cause: super::start_cause(cause),
                },
            );
        } else {
            self.start_failures.unknown(crate::conversations::uuid(id)?);
        }
        let routes = self.fail_actions(id, cause).await?;
        // Report before cleanup, so a failing cleanup can never hide the failure from the user.
        self.report_failure(id, &routes, cause).await?;
        // Its replacement failed: with the count, a page whose run is still open says so (GW-I-702). A helper's lead isn't
        // told here: each such word is a new wake for it, and its answer starts the helper once more.
        let losses = slot.stops.swap(0, Ordering::AcqRel);
        if losses > 0 {
            let retry_in_secs = None;
            self.recovery_notice(
                id,
                tqa_types::SandboxState::Failed,
                tqa_types::SandboxRecovery {
                    losses,
                    retry_in_secs,
                },
            )?;
        }
        self.retire(id, slot, super::Teardown::StartFailed).await
    }

    /// Keeps why the last start for a task ended, until its next one ([`super::start_failures`]).
    pub(super) fn keep_start_failure(
        &self,
        id: &ConversationId,
        ended: super::start_failures::Ended,
    ) {
        if let Ok(task) = crate::conversations::uuid(id) {
            self.start_failures.keep(task, ended);
        }
    }

    /// Marks every queued action of the conversation failed with the cause's wire code and returns their routes. Another
    /// task's message never goes later either, so its sender is told (GW-I-682).
    pub(super) async fn fail_actions(
        &self,
        id: &ConversationId,
        cause: &GatewayError,
    ) -> Result<Vec<String>, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let code = match cause {
            // Its own reason, as a turn refused at the hand-over has it (GW-I-582).
            GatewayError::RuntimeTooOld(_) => crate::actions::held::RUNTIME_TOO_OLD,
            cause => failure_code(cause).as_str(),
        };
        // Kept beside it, so a page opened later says what the open one was told (GW-I-636).
        let known = super::start_cause(cause).map(tqa_types::StartCause::as_str);
        let pool = &self.services.pool;
        let rows = self
            .bounded(super::failed_actions::store(
                pool,
                conversation,
                super::failed_actions::Which::All,
                code,
                known,
            ))
            .await?;
        // Another task's message is told to who sent it: it would wait for an answer for good (GW-I-682).
        let why = crate::task_messages::Why::NotStarted;
        let untold = rows
            .iter()
            .filter_map(|row| {
                super::unsent::message(
                    id,
                    (&row.key, row.user_id),
                    row.queued_frame.as_deref(),
                    why,
                )
            })
            .collect();
        self.tell_senders(id, untold);
        Ok(rows.into_iter().map(|row| row.route).collect())
    }

    /// Logs one WARN per failed action and tells every open stream, with a bounded, secret-free cause; then the queue,
    /// so the message the failure dropped is seen as such (GW-I-322), live and after a reload alike.
    pub(super) async fn report_failure(
        &self,
        id: &ConversationId,
        routes: &[String],
        cause: &GatewayError,
    ) -> Result<(), GatewayError> {
        if routes.is_empty() {
            tracing::warn!(conversation_id = %id, cause = %cause, "sandbox failed with no queued action");
        }
        for route in routes {
            tracing::warn!(conversation_id = %id, route = %route, cause = %cause, "queued action failed");
        }
        let mut notice = cause.frame();
        if let tqa_types::ServerFrame::Error {
            code,
            retryable,
            message,
            cause: why,
            ..
        } = &mut notice
        {
            // A failed action is retryable by sending it again as a new action, unless every start ends the same way.
            *code = failure_code(cause);
            *why = super::start_cause(cause);
            *retryable = *why != Some(tqa_types::StartCause::History);
            // A gone engine is said in words the owner can act on, as the link's refusal says it (GW-I-123).
            if *code == tqa_types::ErrorCode::DecisionEngineUnavailable {
                *message = super::Refused::EngineGone.notice().1.into();
            }
        }
        self.services.events.control(id, notice)?;
        self.state_notice(id, tqa_types::SandboxState::Failed)?;
        if !routes.is_empty() {
            self.publish_dropped(id).await;
        }
        Ok(())
    }

    /// Shows the task's streams the message a failure dropped (GW-I-322); a failure to tell them is logged.
    async fn publish_dropped(&self, id: &ConversationId) {
        let told =
            crate::actions::held::publish(&self.services.pool, &self.services.events, id, None)
                .await;
        if let Err(error) = told {
            tracing::warn!(conversation_id = %id, code = error.code(), "the dropped message could not be told to the task's streams");
        }
    }
}

/// Why a sandbox that is gone ended, where that can be told apart: its memory, a kill from outside that the engine doesn't
/// explain (it can miss that it was the memory; GW-I-690), or a history no start can go on with.
pub(super) const fn known_end(ended: &tqa_sandbox::SandboxError) -> Option<tqa_types::StartCause> {
    match ended {
        tqa_sandbox::SandboxError::OutOfMemory => Some(tqa_types::StartCause::Memory),
        tqa_sandbox::SandboxError::RuntimeExited {
            code: tqa_sandbox::KILLED_EXIT,
        } => Some(tqa_types::StartCause::Killed),
        tqa_sandbox::SandboxError::RuntimeExited {
            code: tqa_sandbox::HISTORY_FULL_EXIT,
        } => Some(tqa_types::StartCause::History),
        _ => None,
    }
}

/// The wire code of a failed action: `runtime_start_failed` for a runtime that exited or was ended, `decision_engine_unavailable` for a
/// task whose engine is gone, `unsupported_protocol` for an environment too old for what the task's person left out,
/// otherwise `sandbox_failed`.
pub(super) fn failure_code(cause: &GatewayError) -> tqa_types::ErrorCode {
    match cause {
        GatewayError::SandboxMemory | GatewayError::RuntimeExited { .. } => {
            tqa_types::ErrorCode::RuntimeStartFailed
        }
        GatewayError::Conflict("decision_engine_unavailable") => {
            tqa_types::ErrorCode::DecisionEngineUnavailable
        }
        GatewayError::RuntimeTooOld(_) => tqa_types::ErrorCode::UnsupportedProtocol,
        _ => tqa_types::ErrorCode::SandboxFailed,
    }
}

/// What one pass observed of a sandbox: whether its conversation is pinned or keeps a desktop sign-in, and the timers
/// it runs under.
pub(super) struct Activity {
    /// Why the task may not run any more, if it may not.
    pub refused: Option<crate::workspaces::may_run::MayNot>,
    pub pinned: bool,
    /// The task keeps its desktop sign-in and has a desktop (ADR-0039 section 6, amended for 18.0): idle never retires
    /// it, as a pin; without a desktop the switch keeps nothing alive.
    pub keep_sign_in: bool,
    pub timers: Timers,
}

/// A timer the sandbox was admitted with; one admitted before they were recorded follows the current setting.
fn admitted_with(captured: Option<i32>, current: u32) -> Duration {
    Duration::from_secs(
        captured
            .and_then(|value| u64::try_from(value).ok())
            .unwrap_or(u64::from(current)),
    )
}

/// A sandbox's idle and lifetime delays, fixed when it was admitted (ADR-0028 slice 5).
pub(super) struct Timers {
    pub idle: std::time::Duration,
    pub max_lifetime: std::time::Duration,
}
