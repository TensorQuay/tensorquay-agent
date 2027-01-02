//! Slots, eviction and the fair queue (ARCHITECTURE §4.4, ADR-0016).
//! A conversation waits when it has accepted work but no sandbox record: derived from the store, never stored.
use super::SandboxManager;
use crate::GatewayError;
use sqlx::PgConnection;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Notify;
use tqa_types::{
    ConversationId, QueuePosition, QueueReason, SandboxState, SandboxSummary, ServerFrame,
};
use uuid::Uuid;

/// The admission task also runs on this period, so a missed wakeup only delays admission.
const PERIOD: Duration = Duration::from_secs(1);
/// At most this many waiting conversations are ordered per pass; later ones keep their place for the next pass.
const MAX_WAITING: i64 = 1024;
/// Eviction looks at this many of the least recently active sandboxes for one that is idle.
const EVICTION_CANDIDATES: i64 = 16;
/// The longest an eviction counts as in flight: past it the next pass may choose another victim even if this one's slot
/// is still there (its conversation took a new sandbox under the same slot, or its retire never reported). Above a
/// destroy's bound, so an eviction that is merely slow is never doubled.
const EVICTION_BOUND: Duration = Duration::from_mins(2);

#[derive(Default)]
pub(super) struct Queue {
    wake: Notify,
    /// Held for a whole pass, and by a withdrawal, so a withdrawn task's notice never comes before a stale pass's.
    pass: tokio::sync::Mutex<()>,
    published: Mutex<HashMap<ConversationId, QueuePosition>>,
    /// The sandbox being evicted, and its owner.
    evicting: Mutex<Option<(ConversationId, Uuid, Instant)>>,
    /// The runs that found no place, and since when ([`super::line`]).
    pub(super) line: super::line::Line,
    /// Where a test holds a pass ([`super::PassHold`]).
    #[cfg(feature = "testing")]
    hold: super::pass_hold::PassGate,
    /// Where a test holds whoever has just decided that a sandbox goes, before it asks for it.
    #[cfg(feature = "testing")]
    asks: super::pass_hold::PassGate,
}

impl Queue {
    /// Forgets the eviction of `id`, when it is the one in flight: it waits instead (a turn in flight, GW-I-309), so
    /// another eviction may go.
    pub(super) fn release_eviction(&self, id: &ConversationId) {
        if let Ok(mut evicting) = self.evicting.lock()
            && evicting.as_ref().is_some_and(|(victim, _, _)| victim == id)
        {
            *evicting = None;
        }
    }
}

/// What a pass did with one waiting conversation.
enum Grant {
    Admitted,
    Waiting,
    /// Its waiting work was cancelled after the pass read the queue: neither admitted nor listed.
    Withdrawn,
}

struct Waiting {
    conversation: Uuid,
    owner: Uuid,
    workspace: Uuid,
    live: i64,
    /// Its environment declares `desktop`: it also waits for a free Desktop (`desktop.max_sessions`, ADR-0039).
    desktop: bool,
    /// Where it runs: its workspace's backend, recorded on the task; its queued notice names it.
    backend: tqa_types::SandboxBackend,
    /// The image its task is bound to, and its environment's now, to which its next start may move it.
    images: [Option<String>; 2],
    /// Another task waits on the same workspace with an older turn, and its owner's cap would admit it: this one goes
    /// after it, as the workspace's hand-over orders turns (GW-I-258).
    behind: bool,
}

/// What one pass decides from, as the store stood at one moment.
struct View {
    /// What waits, in service order.
    waiting: Vec<Waiting>,
    /// The workspaces of those that another task's sandbox holds.
    held: HashSet<Uuid>,
    /// The host's sandbox records, starting and live: what the slots are counted against.
    live: i64,
    /// Those whose environment declares `desktop`.
    desktops: i64,
}

/// The sandbox records there are, starting and live: all of them, or `owner`'s, or only Desktops.
async fn count_live(
    connection: &mut PgConnection,
    owner: Option<Uuid>,
    desktops: bool,
) -> Result<i64, GatewayError> {
    Ok(sqlx::query_scalar!(
        "SELECT count(*) AS \"live!\" FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id \
         WHERE ($1::uuid IS NULL OR c.owner_id=$1) AND (NOT $2::bool OR EXISTS (SELECT 1 FROM templates t \
         WHERE t.name=c.template AND 'desktop'=ANY(t.capabilities)))",
        owner,
        desktops
    )
    .fetch_one(connection)
    .await?)
}

impl SandboxManager {
    /// Wakes the admission task: a slot may be free, or new work waits.
    pub(crate) fn nudge_admission(&self) {
        self.admission.wake.notify_one();
    }

    /// Called once a cancel took a task's waiting work: if nothing else waits and no slot was granted, the task left
    /// the slot queue, and open streams stop showing it queued (no sandbox, as before its first message). A slot
    /// already granted keeps starting its sandbox, which idles out. Runs between passes, so a pass that read the queue
    /// before the cancel has published before this. The tasks behind it move up at the next pass.
    ///
    /// # Errors
    /// Fails on a bounded storage error.
    pub(crate) async fn withdrawn(&self, id: &ConversationId) -> Result<(), GatewayError> {
        let _pass = self.admission.pass.lock().await;
        self.left_the_queue(id).await?;
        self.nudge_admission();
        Ok(())
    }

    /// [`Self::withdrawn`] for a caller that holds the pass's lock.
    pub(super) async fn left_the_queue(&self, id: &ConversationId) -> Result<(), GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let left = self
            .bounded(async {
                Ok(sqlx::query_scalar!(
                    "SELECT NOT EXISTS(SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='queued') \
                     AND NOT EXISTS(SELECT 1 FROM sandbox_instances WHERE conversation_id=$1)",
                    conversation
                )
                .fetch_one(&self.services.pool)
                .await?)
            })
            .await?;
        if left.unwrap_or(false) {
            self.forget_position(id)?;
            self.state_notice(id, SandboxState::Destroyed)?;
        }
        Ok(())
    }

    /// Starts the owned admission task; it stops with the gateway.
    pub(crate) fn start_admission(self: &Arc<Self>) {
        let manager = self.clone();
        self.services
            .tasks
            .spawn(async move { manager.admission_loop().await });
    }

    async fn admission_loop(self: Arc<Self>) {
        let mut timer = tokio::time::interval(PERIOD);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {biased;
                () = self.services.cancel.cancelled() => return,
                () = self.admission.wake.notified() => {}
                _ = timer.tick() => {}
            }
            if let Err(error) = self.admission_pass().await {
                tracing::debug!(code = error.code(), "admission pass deferred");
            }
        }
    }

    /// Runs one admission pass now. The owned admission task runs the same pass on every nudge and every second;
    /// this entry point exists so a caller can wait for a pass deterministically.
    ///
    /// # Errors
    /// Fails on a bounded storage error.
    pub async fn admission_pass_now(self: &Arc<Self>) -> Result<(), GatewayError> {
        self.admission_pass().await
    }

    /// Holds the next admission pass between its read of the line and its read of the free places, until the returned
    /// hold is released (GW-I-491, GW-I-492). There is no endpoint.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn hold_next_pass(&self) -> super::PassHold {
        self.admission.hold.hold()
    }

    /// Holds the next hand-over, eviction or administrator's Stop between its choice of a sandbox and its asking for it,
    /// until the returned hold is released (GW-I-593). There is no endpoint.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn hold_next_ask(&self) -> super::PassHold {
        self.admission.asks.hold()
    }

    /// What the pass decides from, once what must come first is done: stored work whose request is gone gets its
    /// worker (GW-I-467), the work of an engine that is gone fails (ADR-0013), and a turn that never goes is withdrawn
    /// before the order is read, so it keeps no later one behind it (GW-I-461); so is a channel's wake that has lost its
    /// ground (GW-I-649). Called under the pass's lock.
    async fn tidied_view(self: &Arc<Self>, per_user: u32) -> Result<View, GatewayError> {
        self.begin_unbegun().await?;
        let engines = self.enabled_engines();
        self.fail_missing_engines(&engines).await?;
        self.withdraw_refused().await?;
        self.withdraw_left_wakes().await?;
        self.view(&engines, per_user).await
    }

    /// The line and what is live, from one snapshot of the store. Read one by one, a sandbox that ended in between
    /// still counted in the line's order but no longer in the places, and a later message took its place ahead of a run
    /// that had waited longer (GW-I-491).
    async fn view(&self, engines: &[String], per_user: u32) -> Result<View, GatewayError> {
        self.bounded(async {
            let mut transaction = self.services.pool.begin().await?;
            sqlx::query!("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *transaction)
                .await?;
            let waiting = self.waiting(&mut transaction, engines, per_user).await?;
            #[cfg(feature = "testing")]
            self.admission.hold.pass().await;
            // Once for the whole line: only a task whose workspace is held is asked about by itself (GW-I-650).
            let workspaces: Vec<Uuid> = waiting.iter().map(|entry| entry.workspace).collect();
            let held = if workspaces.is_empty() {
                HashSet::new()
            } else {
                let held = super::lease::held(&mut transaction, &workspaces).await?;
                held.into_iter().map(|held| held.workspace).collect()
            };
            let live = count_live(&mut transaction, None, false).await?;
            let desktops = count_live(&mut transaction, None, true).await?;
            transaction.commit().await?;
            Ok(View {
                waiting,
                held,
                live,
                desktops,
            })
        })
        .await
    }

    /// Admits waiting work while slots are free, publishes positions, and evicts one idle sandbox when none is.
    async fn admission_pass(self: &Arc<Self>) -> Result<(), GatewayError> {
        let _pass = self.admission.pass.lock().await;
        // One set of limits for the whole pass: an override applies from the next pass (ADR-0028).
        let admission = self.services.settings.current().limits;
        let View {
            waiting,
            mut held,
            live,
            mut desktops,
        } = self.tidied_view(admission.per_user).await?;
        let backends: HashMap<Uuid, tqa_types::SandboxBackend> = waiting
            .iter()
            .map(|entry| (entry.conversation, entry.backend))
            .collect();
        let mut free = i64::from(admission.slots) - live;
        let mut desktop_waiting: Vec<Uuid> = Vec::new();
        let mut owned: HashMap<Uuid, i64> = HashMap::new();
        let mut queue = Vec::new();
        let mut capped: Vec<(Uuid, Uuid)> = Vec::new();
        let mut leased = Vec::new();
        let mut unbuilt = Vec::new();
        for entry in waiting {
            // Its environment's file system is being built: no start could succeed, so it asks for nobody's place and
            // holds nobody up; the build's end wakes the next pass (GW-I-745).
            if self.awaits_build(entry.backend, &entry.images).await {
                unbuilt.push(entry.conversation);
                continue;
            }
            // Turns on one workspace go in acceptance order: never admitted, nor handed the workspace, ahead of an older
            // waiter its owner's cap would admit. Admission's fairness between owners otherwise disagreed with the
            // hand-over's order, and two tasks took the workspace from each other every pass (GW-I-258).
            // It waits for its turn on the workspace, not for a slot: said as the workspace's wait (GW-I-303; in
            // real-world use before 17.0, a lead behind its own helper read "Waiting for a free slot · next" with slots
            // free).
            if entry.behind && self.still_behind(entry.conversation, admission).await? {
                leased.push(entry.conversation);
                continue;
            }
            // Waiting for the workspace, not for a slot: hand over from an idle or dead holder.
            if held.contains(&entry.workspace)
                && let Some(block) = self.lease_block(entry.conversation).await?
            {
                self.hand_over(block).await?;
                leased.push(entry.conversation);
                continue;
            }
            let count = *owned.entry(entry.owner).or_insert(entry.live);
            if count >= i64::from(admission.per_user) {
                capped.push((entry.conversation, entry.owner));
                continue;
            }
            // Each Desktop holds 4 GiB: past the cap it waits for one to end, or for an idle one to give way below.
            if entry.desktop && desktops >= i64::from(admission.desktop_max_sessions) {
                desktop_waiting.push(entry.conversation);
                continue;
            }
            // A container may have to wait for a network of its own; asked last, as asking takes the second's one try.
            let grant = if free > 0 && self.pool_may_serve(entry.backend) {
                self.admit_waiting(entry.conversation).await?
            } else {
                Grant::Waiting
            };
            match grant {
                Grant::Admitted => {
                    free -= 1;
                    // Another task on it waits for it from now on.
                    held.insert(entry.workspace);
                    owned.insert(entry.owner, count + 1);
                    desktops += i64::from(entry.desktop);
                }
                Grant::Waiting => queue.push((entry.conversation, entry.owner)),
                Grant::Withdrawn => {}
            }
        }
        let starting = self.make_room(admission, free, &queue, &capped).await?;
        // A desktop task waits: an idle Desktop whose browser holds no sign-in gives way (ADR-0039 section 10, amended
        // 17 Oct 2026; in real-world use before 17.0, two desktop tasks waited minutes behind finished tasks).
        if !desktop_waiting.is_empty() {
            self.evict_for(None, true, admission.desktop_max_sessions)
                .await?;
        }
        let positions: Vec<(Uuid, QueuePosition)> = place_positions(&queue, &capped, starting)
            .chain(
                leased
                    .iter()
                    .filter_map(|id| Some((*id, workspace_position()?))),
            )
            .chain(desktop_positions(&desktop_waiting))
            .chain(super::build_waits::positions(&unbuilt))
            .collect();
        self.publish_positions(&positions, &backends)
    }

    /// The waiting query flags `behind` by the per-user cap alone; whether an older waiter could really start (the
    /// Desktop cap too) is confirmed here, with the hand-over's rule (`lease::admits_waiter`, GW-U-172).
    async fn still_behind(
        &self,
        conversation: Uuid,
        limits: crate::settings::limits::Limits,
    ) -> Result<bool, GatewayError> {
        self.bounded(async {
            let mut connection = self.services.pool.acquire().await?;
            super::lease::behind_older_waiter(
                &mut connection,
                conversation,
                super::lease::Caps::of(
                    &limits,
                    self.config.io_timeout(),
                    &self.services.rootfs_builds.under_way(),
                ),
            )
            .await
        })
        .await
    }

    /// Waiting conversations in service order: owners with the fewest live sandboxes first, then earliest accepted
    /// action. Derived from the store on every pass, so work accepted while the gateway was down is handled by the
    /// first pass after start-up.
    /// A run that is open without a sandbox waits here too, with the moment it found no place (`line`, GW-I-478).
    /// So does a message its last sandbox took and never answered (GW-I-559): of the tasks in the line only, never of all,
    /// or an upgrade would start a sandbox for every task that was ever left unanswered.
    /// A conversation whose profile names a decision engine not in `engines` doesn't wait: a sandbox would only be
    /// refused at the link (ADR-0013). It waits again once the engine is back.
    async fn waiting(
        &self,
        connection: &mut PgConnection,
        engines: &[String],
        per_user: u32,
    ) -> Result<Vec<Waiting>, GatewayError> {
        let (runs, since) = self.line();
        // A message too long for the events' table is a file: SQL alone can't tell that it is one (GW-I-633).
        let files = if runs.is_empty() {
            Vec::new()
        } else {
            crate::events::unanswered_files(&mut *connection, &self.services.storage, &runs).await?
        };
        let rows = sqlx::query!("WITH live AS (SELECT c.owner_id, count(*) AS n FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id GROUP BY c.owner_id), queued AS (SELECT w.conversation_id, MIN(w.since) AS first FROM (SELECT i.conversation_id, i.created_at AS since FROM idempotency i WHERE i.execution_status='queued' UNION ALL SELECT r.id, r.since FROM UNNEST($4::uuid[], $5::timestamptz[]) AS r(id, since) WHERE (SELECT e.lifecycle FROM events e WHERE e.conversation_id=r.id AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1) IN ('run.started','run.resumed') OR EXISTS (SELECT 1 FROM events e WHERE e.conversation_id=r.id AND e.frame->'event'->>'type'='message.user' AND e.seq>COALESCE((SELECT MAX(s.seq) FROM events s WHERE s.conversation_id=r.id AND s.lifecycle='run.started'),0)) OR r.id=ANY($6::uuid[])) w GROUP BY w.conversation_id), waiting AS (SELECT w.conversation_id, c.owner_id, c.workspace_id, MIN(w.first) AS first FROM queued w JOIN conversations c ON c.id=w.conversation_id WHERE c.state='active' AND (c.profile->>'decision_engine' IS NULL OR c.profile->>'decision_engine' = ANY($2)) AND NOT EXISTS (SELECT 1 FROM sandbox_instances s WHERE s.conversation_id=w.conversation_id) GROUP BY w.conversation_id, c.owner_id, c.workspace_id) SELECT w.conversation_id AS \"conversation_id!\", w.owner_id AS \"owner_id!\", w.workspace_id AS \"workspace_id!\", COALESCE(l.n,0) AS \"live!\", EXISTS(SELECT 1 FROM waiting o LEFT JOIN live ol ON ol.owner_id=o.owner_id WHERE o.workspace_id=w.workspace_id AND o.conversation_id<>w.conversation_id AND o.first<w.first AND COALESCE(ol.n,0)<$3) AS \"behind!\", EXISTS (SELECT 1 FROM conversations d JOIN templates t ON t.name=d.template WHERE d.id=w.conversation_id AND 'desktop'=ANY(t.capabilities)) AS \"desktop!\", (SELECT b.backend FROM conversations b WHERE b.id=w.conversation_id) AS \"backend!\", (SELECT b.template_digest FROM conversations b WHERE b.id=w.conversation_id) AS \"bound?\", (SELECT t.image FROM conversations b JOIN templates t ON t.name=b.template WHERE b.id=w.conversation_id AND t.enabled AND (t.check_state<>'refused' OR t.check_reason LIKE 'rootfs_%')) AS \"current?\" FROM waiting w LEFT JOIN live l ON l.owner_id=w.owner_id ORDER BY COALESCE(l.n,0), w.first, w.conversation_id LIMIT $1", MAX_WAITING, engines, i64::from(per_user), &runs[..], &since[..], &files[..])
                .fetch_all(connection)
                .await?;
        Ok(rows
            .into_iter()
            .map(|row| Waiting {
                conversation: row.conversation_id,
                owner: row.owner_id,
                workspace: row.workspace_id,
                live: row.live,
                behind: row.behind,
                desktop: row.desktop,
                backend: crate::workspaces::backend::parse(&row.backend)
                    .unwrap_or(self.config.backend),
                images: [row.bound, row.current],
            })
            .collect())
    }

    /// The installation's enabled decision engines, from the live settings.
    fn enabled_engines(&self) -> Vec<String> {
        self.services
            .settings
            .current()
            .decision_engines
            .iter()
            .filter(|engine| engine.enabled)
            .map(|engine| engine.name.clone())
            .collect()
    }

    /// Fails, once, the queued work of conversations without a sandbox whose profile names an engine the installation
    /// no longer has or has disabled, and tells their owners (ADR-0013 point 6): admission leaves them alone, so the
    /// work would otherwise show as queued for ever. A message after the engine is back runs again.
    async fn fail_missing_engines(&self, engines: &[String]) -> Result<(), GatewayError> {
        let stranded = self
            .bounded(async {
                Ok(sqlx::query_scalar!("SELECT DISTINCT i.conversation_id AS \"conversation_id!\" FROM idempotency i JOIN conversations c ON c.id=i.conversation_id WHERE i.execution_status='queued' AND c.state='active' AND c.profile->>'decision_engine' IS NOT NULL AND NOT (c.profile->>'decision_engine' = ANY($1)) AND NOT EXISTS (SELECT 1 FROM sandbox_instances s WHERE s.conversation_id=i.conversation_id) LIMIT $2", engines, MAX_WAITING)
                    .fetch_all(&self.services.pool)
                    .await?)
            })
            .await?;
        let cause = GatewayError::Conflict("decision_engine_unavailable");
        for conversation in stranded {
            let id: ConversationId = conversation
                .to_string()
                .parse()
                .map_err(|_| GatewayError::StoreUnavailable)?;
            self.forget_position(&id)?;
            let routes = self.fail_actions(&id, &cause).await?;
            if !routes.is_empty() {
                self.report_failure(&id, &routes, &cause).await?;
            }
        }
        Ok(())
    }

    /// Takes a slot for a waiting conversation and starts its worker, only while it still has waiting work: a cancel
    /// since this pass read the queue withdrew it (GW-I-173).
    async fn admit_waiting(self: &Arc<Self>, conversation: Uuid) -> Result<Grant, GatewayError> {
        let id: ConversationId = conversation
            .to_string()
            .parse()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        // The worker's slot before the record: a full slot table leaves the work waiting, never a record that no worker
        // serves (GW-I-251, GW-U-171). Held until the worker is scheduled, so it can't be evicted in between.
        let _slot = match self.slot(&id) {
            Ok(slot) => slot,
            Err(GatewayError::Busy) => return Ok(Grant::Waiting),
            Err(error) => return Err(error),
        };
        match self.admit_waiting_work(&id).await {
            Ok(true) => {
                self.forget_position(&id)?;
                // An open stream moves from `queued` to `creating` before the worker starts the sandbox.
                self.state_notice(&id, tqa_types::SandboxState::Creating)?;
                self.schedule(&id)?;
                Ok(Grant::Admitted)
            }
            Ok(false) => Ok(Grant::Withdrawn),
            Err(GatewayError::Busy | GatewayError::NotFound | GatewayError::Conflict(_)) => {
                Ok(Grant::Waiting)
            }
            Err(error) => Err(error),
        }
    }

    /// Publishes `queued` with the position, only when it changed.
    fn publish_positions(
        &self,
        positions: &[(Uuid, QueuePosition)],
        backends: &HashMap<Uuid, tqa_types::SandboxBackend>,
    ) -> Result<(), GatewayError> {
        let mut published = self
            .admission
            .published
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        let current: HashMap<ConversationId, QueuePosition> = positions
            .iter()
            .filter_map(|(id, ahead)| Some((id.to_string().parse().ok()?, *ahead)))
            .collect();
        for (id, ahead) in &current {
            if published.get(id) != Some(ahead) {
                let backend = crate::conversations::uuid(id)
                    .ok()
                    .and_then(|uuid| backends.get(&uuid).copied())
                    .unwrap_or(self.config.backend);
                self.services
                    .events
                    .control(id, queued_notice(id, backend, *ahead))?;
            }
        }
        *published = current;
        Ok(())
    }

    pub(super) fn forget_position(&self, id: &ConversationId) -> Result<(), GatewayError> {
        self.admission
            .published
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .remove(id);
        Ok(())
    }

    /// The last published wait, without a database lookup (also used just before cancelling a queued helper).
    pub(crate) fn published_position(
        &self,
        id: &ConversationId,
    ) -> Result<Option<QueuePosition>, GatewayError> {
        Ok(self
            .admission
            .published
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(id)
            .copied())
    }

    /// The position of a waiting conversation, for a stream that opens now.
    ///
    /// # Errors
    /// Fails on a bounded storage error.
    pub(crate) async fn queue_position(
        &self,
        id: &ConversationId,
    ) -> Result<Option<QueuePosition>, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        if let Some(position) = self.published_position(id)? {
            return Ok(Some(position));
        }
        let engines = self.enabled_engines();
        let per_user = self.services.settings.current().limits.per_user;
        let (waiting, desktops) = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                let waiting = self.waiting(&mut connection, &engines, per_user).await?;
                Ok((waiting, count_live(&mut connection, None, true).await?))
            })
            .await?;
        let Some((ahead, entry)) = waiting
            .iter()
            .zip(0_u32..)
            .find(|(entry, _)| entry.conversation == conversation)
            .map(|(entry, ahead)| (ahead, entry))
        else {
            return Ok(None);
        };
        let limits = self.services.settings.current().limits;
        if self.awaits_build(entry.backend, &entry.images).await {
            return Ok(super::build_waits::position());
        }
        Ok(
            if (entry.behind && self.still_behind(conversation, limits).await?)
                || self.lease_block(conversation).await?.is_some()
            {
                workspace_position()
            } else if entry.live >= i64::from(limits.per_user) {
                own_limit_position(ahead)
            } else if entry.desktop && desktops >= i64::from(limits.desktop_max_sessions) {
                // As the pass says it, before the first one has (GW-I-758): behind the Desktop tasks only.
                let before = waiting.iter().zip(0..ahead);
                desktop_position(before.filter(|(entry, _)| entry.desktop).count())
            } else {
                slot_position(ahead)
            },
        )
    }

    /// Another task's sandbox holds this conversation's workspace.
    ///
    /// # Errors
    /// A bounded store failure.
    pub(super) async fn lease_block(
        &self,
        conversation: Uuid,
    ) -> Result<Option<super::lease::Block>, GatewayError> {
        self.bounded(async {
            let mut connection = self.services.pool.acquire().await?;
            let building = self.services.rootfs_builds.under_way();
            let caps = self.waiter_caps(&building);
            super::lease::block(&mut connection, conversation, caps).await
        })
        .await
    }

    /// Retires the lease holder for the task that waits for its workspace, when it may hand over (idle or dead).
    async fn hand_over(self: &Arc<Self>, block: super::lease::Block) -> Result<(), GatewayError> {
        // One still being made is asked for by a later pass, once it is there.
        let Some(sandbox) = block.sandbox.filter(|_| block.handoff) else {
            return Ok(());
        };
        let id: ConversationId = block
            .holder
            .to_string()
            .parse()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        #[cfg(feature = "testing")]
        self.admission.asks.pass().await;
        // Gone since, it holds nothing any more: the next pass finds the workspace free.
        self.retire_sandbox(&id, &sandbox, super::Teardown::HandOver)
            .map(|_| ())
    }

    /// Makes room for a files request that must start its task's sandbox while no place is free (ADR-0030's amendment
    /// of 6 Dec 2026, point 5), as for queued work: a lease holder that may hand over (idle or dead) is retired; for an
    /// owner at its cap, the least recently active idle sandbox of its own; on a full host, the owner's, else anyone's.
    /// Nobody else's sandbox goes when that frees no place for this one. The request itself never queues: it asks
    /// again for a place while it waits.
    ///
    /// # Errors
    /// A bounded store failure.
    pub(crate) async fn make_room_for_files(
        self: &Arc<Self>,
        id: &ConversationId,
    ) -> Result<(), GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        // Its own sandbox is starting or retiring: that is the wait, and nobody else's is asked to go.
        let own = self
            .bounded(async {
                Ok(sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM sandbox_instances WHERE conversation_id=$1) AS \"granted!\"",
                    conversation
                )
                .fetch_one(&self.services.pool)
                .await?)
            })
            .await?;
        if own {
            return Ok(());
        }
        if let Some(block) = self.lease_block(conversation).await? {
            return self.hand_over(block).await;
        }
        let (on_host, of_owner) = self
            .bounded(async {
                let count = sqlx::query_scalar!("SELECT count(*) FROM sandbox_instances")
                    .fetch_one(&self.services.pool)
                    .await?
                    .unwrap_or(0);
                let owned = sqlx::query_scalar!("SELECT count(*) FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id WHERE c.owner_id=(SELECT owner_id FROM conversations WHERE id=$1)", conversation)
                    .fetch_one(&self.services.pool)
                    .await?
                    .unwrap_or(0);
                Ok((count, owned))
            })
            .await?;
        let limits = self.services.settings.current().limits;
        let owner = self.owner(conversation).await?;
        if of_owner >= i64::from(limits.per_user) {
            self.evict_one(Some(owner), false).await?;
        } else if on_host >= i64::from(limits.slots)
            && self.evict_one(Some(owner), false).await?.is_none()
        {
            self.evict_one(None, false).await?;
        }
        Ok(())
    }

    /// Makes room when work waits: on a full host, the least recently active idle sandbox; for an owner at its cap, one
    /// of its own, since a busy or pinned own sandbox is never evicted and that owner's work stays
    /// queued. Returns the task whose only wait is then its owner's own idle sandbox retiring: from that person's side
    /// it is starting (GW-I-158).
    async fn make_room(
        self: &Arc<Self>,
        limits: crate::settings::limits::Limits,
        free: i64,
        queue: &[(Uuid, Uuid)],
        capped: &[(Uuid, Uuid)],
    ) -> Result<Option<Uuid>, GatewayError> {
        if free <= 0
            && let Some(&(first, owner)) = queue.first()
            && let Some(retiring) = self.evict_for(None, false, limits.slots).await?
        {
            return Ok((retiring == owner).then_some(first));
        }
        let mut owners: Vec<Uuid> = capped.iter().map(|(_, owner)| *owner).collect();
        owners.dedup();
        for owner in owners {
            let Some(retiring) = self.evict_for(Some(owner), false, limits.per_user).await? else {
                continue;
            };
            let first = capped
                .iter()
                .find(|(_, of)| *of == owner)
                .map(|(id, _)| *id);
            return Ok(first.filter(|_| retiring == owner));
        }
        Ok(None)
    }

    /// An eviction for the pass ([`Self::evict_one`]), unless a place it would free came free since the pass looked:
    /// with fewer than `cap` of them live now, nobody goes, and the next pass, which that sandbox's end asked for, gives
    /// the place (GW-I-492).
    async fn evict_for(
        self: &Arc<Self>,
        owner: Option<Uuid>,
        desktops: bool,
        cap: u32,
    ) -> Result<Option<Uuid>, GatewayError> {
        let now = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                count_live(&mut connection, owner, desktops).await
            })
            .await?;
        if now < i64::from(cap) {
            return Ok(None);
        }
        self.evict_one(owner, desktops).await
    }

    /// Retires the least recently active idle sandbox: live, not pinned, no queued work, no active run and no running
    /// watcher (ADR-0042). Busy and pinned sandboxes are never evicted. One eviction is in flight at a time.
    /// Returns the owner of the sandbox whose eviction is requested or already in flight, if any. `owner` limits new
    /// candidates to that owner; `desktops` to Desktops, for a waiting desktop task (GW-I-305). Whatever waits, a
    /// Desktop goes only when its browser profile is known empty and nobody holds its screen (GW-I-308). A sandbox with
    /// a turn in flight (one its runtime took and hasn't started a run for) is no candidate (`lease::turn_in_flight`);
    /// a cancel is no turn (GW-I-408).
    async fn evict_one(
        self: &Arc<Self>,
        owner: Option<Uuid>,
        desktops: bool,
    ) -> Result<Option<Uuid>, GatewayError> {
        {
            let mut evicting = self
                .admission
                .evicting
                .lock()
                .map_err(|_| GatewayError::StoreUnavailable)?;
            // One eviction at a time, but only while it is really under way: a victim whose destroy failed (its slot
            // kept, unconfirmed, the retire retried in the background) no longer holds every other eviction back
            // (GW-I-310, a live check before 17.0: a waiter got in only when an unrelated sandbox idled out).
            if let Some((victim, of, asked)) = evicting.as_ref()
                && still_evicting(self.victim_unconfirmed(victim)?, asked.elapsed())
            {
                return Ok(Some(*of));
            }
            *evicting = None;
        }
        let candidates = self
            .bounded(async {
                Ok(sqlx::query!("SELECT s.conversation_id,s.sandbox_id,c.owner_id,EXISTS (SELECT 1 FROM templates t WHERE t.name=c.template AND 'desktop'=ANY(t.capabilities)) AS \"desktop!\" FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id WHERE s.phase='live' AND NOT c.pinned AND NOT (c.keep_sign_in AND EXISTS (SELECT 1 FROM templates t WHERE t.name=c.template AND 'desktop'=ANY(t.capabilities))) AND NOT EXISTS (SELECT 1 FROM idempotency i WHERE i.conversation_id=s.conversation_id AND (i.execution_status IN ('queued','sending') OR (i.execution_status='delivered' AND i.route LIKE '%/messages' AND i.updated_at > CURRENT_TIMESTAMP - make_interval(secs => $4) AND i.updated_at > COALESCE((SELECT MAX(e.created_at) FROM events e WHERE e.conversation_id=s.conversation_id AND e.lifecycle IS NOT NULL), '-infinity'::timestamptz) AND COALESCE((SELECT e.lifecycle FROM events e WHERE e.conversation_id=s.conversation_id AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1), '') NOT IN ('run.started', 'run.resumed')))) AND ($2::uuid IS NULL OR c.owner_id=$2) AND (NOT $3::bool OR EXISTS (SELECT 1 FROM templates t WHERE t.name=c.template AND 'desktop'=ANY(t.capabilities))) ORDER BY s.last_action_at LIMIT $1", EVICTION_CANDIDATES, owner, desktops, (self.config.io_timeout() * 3).as_secs_f64())
                    .fetch_all(&self.services.pool)
                    .await?)
            })
            .await?;
        for candidate in candidates {
            let active = self
                .bounded(crate::events::run_activity(
                    &self.services.pool,
                    candidate.conversation_id,
                ))
                .await?;
            if active == crate::events::RunActivity::Active {
                continue;
            }
            // A sandbox whose watcher runs keeps its slot (ADR-0042).
            if self
                .bounded(crate::watchers::watching(
                    &self.services.pool,
                    candidate.conversation_id,
                ))
                .await?
            {
                continue;
            }
            let id: ConversationId = candidate
                .conversation_id
                .to_string()
                .parse()
                .map_err(|_| GatewayError::StoreUnavailable)?;
            // A Desktop whose browser may hold a sign-in, or whose screen a person has, keeps its place (ADR-0039
            // section 10), for a waiting desktop and for a slot alike.
            if candidate.desktop && !crate::screen::may_retire(&id) {
                continue;
            }
            #[cfg(feature = "testing")]
            self.admission.asks.pass().await;
            let Some(sandbox) = candidate.sandbox_id else {
                continue;
            };
            if !self.retire_sandbox(&id, &sandbox, super::Teardown::Eviction)? {
                // Gone since it was chosen: a place may be free now, or its task has a new sandbox. The next pass counts
                // again and chooses again, and no eviction is in flight meanwhile (GW-I-593).
                self.nudge_admission();
                return Ok(Some(candidate.owner_id));
            }
            *self
                .admission
                .evicting
                .lock()
                .map_err(|_| GatewayError::StoreUnavailable)? =
                Some((id, candidate.owner_id, Instant::now()));
            return Ok(Some(candidate.owner_id));
        }
        Ok(None)
    }

    /// Whether `id`'s slot is there and its sandbox's destroy failed (`Some(true)`) or not (`Some(false)`); `None` without
    /// a slot.
    fn victim_unconfirmed(&self, id: &ConversationId) -> Result<Option<bool>, GatewayError> {
        Ok(self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(id)
            .map(|slot| slot.unconfirmed.load(std::sync::atomic::Ordering::Acquire)))
    }
}

/// Whether an eviction asked for `elapsed` ago is still under way: its victim's slot is there (`unconfirmed` is `Some`),
/// its destroy hasn't failed, and it is within [`EVICTION_BOUND`].
fn still_evicting(unconfirmed: Option<bool>, elapsed: Duration) -> bool {
    unconfirmed == Some(false) && elapsed < EVICTION_BOUND
}

/// What each task waiting for a place reads, `queue` in its order and `capped` whose owners are at their cap; `starting`
/// is the one its owner's own idle sandbox makes room for. Owners at their cap are not counted ahead of anyone; everyone
/// eligible is served before them.
fn place_positions(
    queue: &[(Uuid, Uuid)],
    capped: &[(Uuid, Uuid)],
    starting: Option<Uuid>,
) -> impl Iterator<Item = (Uuid, QueuePosition)> {
    let ahead_of_capped = u32::try_from(queue.len()).unwrap_or(u32::MAX);
    queue
        .iter()
        .zip(0_u32..)
        .map(|((id, _), ahead)| (*id, slot_position(ahead)))
        .chain(
            capped
                .iter()
                .map(move |(id, _)| (*id, own_limit_position(ahead_of_capped))),
        )
        .filter_map(move |(id, position)| {
            let position = if starting == Some(id) {
                own_position()
            } else {
                position
            };
            Some((id, position?))
        })
}

/// The unsequenced `session.ready` a waiting conversation receives.
/// A place in the slot queue, clamped to the protocol bound.
fn slot_position(ahead: u32) -> Option<QueuePosition> {
    QueuePosition::new(ahead.min(tqa_types::MAX_QUEUE_AHEAD))
        .ok()
        .map(|position| position.with_reason(QueueReason::Slot))
}

/// Waiting only for the same person's own idle sandbox to retire: starting, from their side (GW-I-158).
fn own_position() -> Option<QueuePosition> {
    QueuePosition::new(0)
        .ok()
        .map(|position| position.with_reason(QueueReason::OwnSandbox))
}

/// Waiting for one of the same person's tasks to end: as many of theirs run as `admission.per_user` allows, whatever
/// places are free (GW-I-629).
fn own_limit_position(ahead: u32) -> Option<QueuePosition> {
    QueuePosition::new(ahead.min(tqa_types::MAX_QUEUE_AHEAD))
        .ok()
        .map(|position| position.with_reason(QueueReason::OwnLimit))
}

/// Waiting for a free Desktop under `desktop.max_sessions` (ADR-0039), each behind the desktop tasks before it.
fn desktop_positions(waiting: &[Uuid]) -> impl Iterator<Item = (Uuid, QueuePosition)> + '_ {
    let places = waiting.iter().enumerate();
    places.filter_map(|(ahead, id)| Some((*id, desktop_position(ahead)?)))
}

fn desktop_position(ahead: usize) -> Option<QueuePosition> {
    let ahead = u32::try_from(ahead).unwrap_or(u32::MAX);
    QueuePosition::new(ahead.min(tqa_types::MAX_QUEUE_AHEAD))
        .ok()
        .map(|position| position.with_reason(QueueReason::DesktopSessions))
}

/// Waiting for the workspace: next as soon as its holder is gone.
fn workspace_position() -> Option<QueuePosition> {
    QueuePosition::new(0)
        .ok()
        .map(|position| position.with_reason(QueueReason::Workspace))
}

pub(crate) fn queued_notice(
    id: &ConversationId,
    backend: tqa_types::SandboxBackend,
    position: QueuePosition,
) -> ServerFrame {
    ServerFrame::SessionReady {
        conversation_id: id.clone(),
        resumed: true,
        sandbox: SandboxSummary::new(backend, SandboxState::Queued),
        queue: Some(position),
    }
}

#[cfg(test)]
#[path = "admission_tests.rs"]
mod tests;

/// What an administrator's stop did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stop {
    /// The retire is asked for; the worker tears the sandbox down.
    Requested,
    /// It was already on its way.
    AlreadyStopping,
}

impl SandboxManager {
    /// An administrator's stop (the Sandboxes page design note, §3.3): eviction's checks without the pinned and
    /// keep-sign-in exclusions, under the eviction lock, then the same retire an eviction delivers. A working or
    /// starting sandbox, one with a message waiting, and a Desktop whose screen a person holds are refused; a sandbox
    /// already stopping answers as stopped.
    ///
    /// # Errors
    /// `404 not_found` without a running sandbox; `409 working` or `409 work_waiting`; store failures.
    pub(crate) async fn stop_by_administrator(
        self: &Arc<Self>,
        id: &ConversationId,
    ) -> Result<Stop, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        let record = self
            .bounded(async {
                Ok(sqlx::query!(
                    "SELECT s.phase, s.sandbox_id, EXISTS (SELECT 1 FROM idempotency i WHERE i.conversation_id=s.conversation_id \
                     AND i.execution_status IN ('queued','sending')) AS \"work_waiting!\", \
                     EXISTS (SELECT 1 FROM templates t WHERE t.name=c.template AND 'desktop'=ANY(t.capabilities)) AS \"desktop!\" \
                     FROM sandbox_instances s JOIN conversations c ON c.id=s.conversation_id WHERE s.conversation_id=$1",
                    conversation
                )
                .fetch_optional(&self.services.pool)
                .await?)
            })
            .await?
            .ok_or(GatewayError::NotFound)?;
        match record.phase.as_str() {
            "starting" => return Err(GatewayError::Conflict("working")),
            "destroying" => return Ok(Stop::AlreadyStopping),
            _ => {}
        }
        if record.work_waiting {
            return Err(GatewayError::Conflict("work_waiting"));
        }
        let active = self
            .bounded(crate::events::run_activity(
                &self.services.pool,
                conversation,
            ))
            .await?;
        if active == crate::events::RunActivity::Active {
            return Err(GatewayError::Conflict("working"));
        }
        // A person holds its screen now. A profile that may hold a sign-in is no refusal: that guard
        // (`screen::may_retire`) is for giving way unasked, and a Stop is a person's choice (GW-I-398).
        if record.desktop && crate::screen::taken_over(id) {
            return Err(GatewayError::Conflict("working"));
        }
        #[cfg(feature = "testing")]
        self.admission.asks.pass().await;
        // Under the eviction lock, as evict_one takes it: one retire asked at a time, so a stop and an eviction never
        // both take the same sandbox's slot for their own, and a start that lands meanwhile sees the switch.
        let _guard = self
            .admission
            .evicting
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        let asked = match &record.sandbox_id {
            Some(sandbox) => self.retire_sandbox(id, sandbox, super::Teardown::Administrator)?,
            None => false,
        };
        // Gone since it was looked at: that one is stopped, and its task's next one stays (GW-I-593).
        Ok(if asked {
            Stop::Requested
        } else {
            Stop::AlreadyStopping
        })
    }
}
