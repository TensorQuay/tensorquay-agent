//! Bounded single-box lifecycle ownership; accepted work lives in the database, not task memory.
mod backend;
mod build_waits;
mod clock;
pub use clock::IdleClock;
pub(crate) use clock::SystemClock;
pub(crate) mod access;
mod admission;
mod diagnostics;
mod failed_actions;
mod held;
mod idle;
pub(crate) mod lease;
mod lifecycle;
mod line;
mod link_away;
mod live_quota;
mod live_usage;
mod losses;
mod networks;
mod overdue;
#[cfg(feature = "testing")]
mod pass_hold;
#[cfg(feature = "testing")]
pub use pass_hold::PassHold;
mod recovery;
mod sampler;
mod settle;
pub(crate) use sampler::Usage;
mod store;
mod strays;
mod teardown;
mod unbegun;
pub(crate) mod unsent;
pub(crate) mod verdict;
pub(crate) use admission::Stop;
pub(crate) use store::Admission;
pub(crate) mod start_failures;
mod worker;
use crate::{
    GatewayConfig, GatewayError, RuntimeTokens, events::EventStore, link::LinkRegistry,
    storage::Storage,
};
pub(crate) use backend::Backend;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use tokio::sync::{Notify, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tqa_sandbox::SandboxHandle;
use tqa_types::{ConversationId, StartCause};

pub(crate) struct Services {
    /// What internal egress rules may not reach; the manager renews its engine inventory (ADR-0035 amendment).
    pub internal: Arc<crate::egress::internal::Guard>,
    /// The live settings; admission and sandbox creation read the limits from one snapshot each (ADR-0028).
    pub settings: Arc<crate::settings::Settings>,
    /// Metrics for the sandbox lifecycle (bounded labels).
    pub telemetry: Arc<crate::telemetry::Telemetry>,
    pub pool: sqlx::PgPool,
    pub tokens: RuntimeTokens,
    pub links: Arc<LinkRegistry>,
    pub storage: Storage,
    pub events: EventStore,
    pub cancel: CancellationToken,
    pub tasks: TaskTracker,
    /// The channels' hub, to publish a notice the hand-over posts (ADR-0014's amendment of 20 Nov 2026, A10).
    pub channels: Arc<crate::channels::Hub>,
    pub idle_clock: Arc<dyn IdleClock>,
    /// Task messages that get no answer, for the gateway to tell their senders (ADR-0042; review of #270, F3): the
    /// manager has no way to store a turn of its own.
    pub undelivered: tokio::sync::mpsc::UnboundedSender<crate::task_messages::Untold>,
    /// Sandboxes that ended under running watchers without their runtime's word on them, for the gateway to tell their
    /// tasks (GW-I-428), the same way.
    pub watchers_ended: tokio::sync::mpsc::UnboundedSender<crate::watchers::Ended>,
    /// The tasks something waits for room in: a report that may go now may find its workspace full (GW-I-727).
    pub no_room: Arc<crate::actions::no_room::Tasks>,
    /// The microVM file systems being built: a task waits for its own (GW-I-745).
    pub rootfs_builds: Arc<crate::environments::RootfsBuilds>,
}

/// Why a sandbox is torn down, as its log line says when the teardown begins (try 8 of 7 Oct 2026: the log named only a
/// finished destroy, so where a minute went couldn't be told).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Teardown {
    /// Another task of the workspace takes it over (the lease's hand-over).
    HandOver,
    /// An idle sandbox makes room for queued work.
    Eviction,
    /// An administrator stopped it from the Sandboxes page (the Sandboxes page design note, §3.3).
    Administrator,
    /// The task's environment changed.
    EnvironmentSwitch,
    /// The task's workspace was deleted.
    WorkspaceDeleted,
    /// A helper its team's stop dropped before its first turn ran (GW-I-312).
    TeamStopped,
    /// Idle past its idle time.
    Idle,
    /// Past its lifetime, idle.
    Lifetime,
    /// Past its lifetime with a run going (the run resumes on a new sandbox).
    LifetimeBusy,
    /// A destroy that was never confirmed, removed before anything else.
    Unconfirmed,
    /// The link refused its runtime.
    Refused,
    /// Its workspace passed the quota.
    Quota,
    /// Its start failed.
    StartFailed,
    /// Its task was deleted.
    TaskDeleted,
    /// It stopped too often to be replaced.
    RepeatedLoss,
    /// A teardown that failed, retried in the background.
    Retry,
    /// At startup, a sandbox no record holds as live, or whose runtime is gone.
    Reconcile,
    /// One that stopped unexpectedly: what the engine still holds of it goes before a replacement.
    Lost,
    /// An old container no record accounts for (the stray sweep).
    Stray,
    /// Its runtime is below the revision a channel's wake needs: it is replaced so the wake reaches a current one
    /// (decided on 21 Nov 2026, C-15). Or its task's tools changed, which a live runtime never takes (GW-I-482).
    RuntimeUpdate,
    /// Its person can no longer edit its workspace (GW-I-461).
    WorkspaceAccess,
    /// Its person was switched off (GW-I-444).
    PersonOff,
}

impl Teardown {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::HandOver => "hand_over",
            Self::Eviction => "eviction",
            Self::Administrator => "administrator",
            Self::EnvironmentSwitch => "environment_switch",
            Self::WorkspaceDeleted => "workspace_deleted",
            Self::TeamStopped => "team_stopped",
            Self::Idle => "idle",
            Self::Lifetime => "lifetime",
            Self::LifetimeBusy => "lifetime_busy",
            Self::Unconfirmed => "unconfirmed",
            Self::Refused => "refused",
            Self::Quota => "quota",
            Self::StartFailed => "start_failed",
            Self::TaskDeleted => "task_deleted",
            Self::RepeatedLoss => "repeated_loss",
            Self::Retry => "retry",
            Self::Reconcile => "reconcile",
            Self::Lost => "lost",
            Self::Stray => "stray",
            Self::RuntimeUpdate => "runtime_update",
            Self::WorkspaceAccess => "workspace_access",
            Self::PersonOff => "person_off",
        }
    }
}

/// Logs a teardown's beginning: every destroy, through `retire` or not, says it (GW-I-259).
pub(crate) fn teardown_begun(conversation_id: &dyn std::fmt::Display, reason: Teardown) {
    tracing::info!(conversation_id = %conversation_id, reason = reason.as_str(), "sandbox teardown begun");
    // Before anything is destroyed: a held screen's hand-back is told by this cause (GW-I-500).
    if let Ok(conversation) = conversation_id
        .to_string()
        .parse::<tqa_types::ConversationId>()
    {
        crate::screen::teardown_begun(&conversation, reason);
    }
}

/// Why a sandbox is created, as its log line says when the create begins.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Create {
    /// Work waits for it (a first start, or after a teardown).
    Work,
    /// It replaces one that stopped unexpectedly.
    Replacement,
    /// Its VM host died before its runtime registered, and the start is made once more.
    StartAgain,
}

impl Create {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Replacement => "replacement",
            Self::StartAgain => "start_again",
        }
    }
}

/// A slot taken before its sandbox is recorded and held until the worker is scheduled, so a full table can't drop it in
/// between (GW-I-251). Dropped unused, it leaves an idle slot the table may drop.
#[must_use]
pub struct SlotHold(#[allow(dead_code)] Arc<Slot>);

/// A sandbox asked to go.
#[derive(Debug)]
struct Ask {
    reason: Teardown,
    /// The sandbox it is for, when it is for that one alone (a hand-over, an eviction, an administrator's Stop): it ends
    /// with it, and never reaches the task's next one (GW-I-593). `None` is for the task, whichever sandbox it has: its
    /// environment changed, or it may not run any more.
    sandbox: Option<String>,
}

impl Slot {
    /// The sandbox that something outside killed before it was ready, when `error` is that ending.
    fn killed(&self, error: &GatewayError) -> Result<Option<SandboxHandle>, GatewayError> {
        if !matches!(
            error,
            GatewayError::RuntimeExited {
                code: tqa_sandbox::KILLED_EXIT
            }
        ) {
            return Ok(None);
        }
        Ok(self
            .handle
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .clone())
    }
}

impl Ask {
    fn is_for(&self, sandbox: &str) -> bool {
        self.sandbox.as_deref().is_none_or(|named| named == sandbox)
    }
}

struct Slot {
    handle: Mutex<Option<SandboxHandle>>,
    // Admit one lifecycle operation at a time; data guards are always released before I/O.
    lifecycle: Semaphore,
    notify: Notify,
    running: AtomicBool,
    // Set when the gateway's start found the sandbox running; its worker then takes the sandbox's age from its record.
    adopted: AtomicBool,
    // Why its sandbox began to end, the first reason kept: a removal that fails is tried again later, by a caller that
    // knows only that (GW-I-558). Taken off when a lost one is gone, as the slot serves its replacement.
    ends_for: Mutex<Option<Teardown>>,
    // Its sandbox was asked to go: the worker retires it at its next pass.
    asked: Mutex<Option<Ask>>,
    // Set when the link refused the sandbox's runtime (a `Refused` code; 0 is none): the worker retires it without a
    // replacement, since a new sandbox would be refused again.
    refused: std::sync::atomic::AtomicU8,
    // The live workspace quota's state for this sandbox; never held across I/O.
    usage: Mutex<live_quota::LiveState>,
    // Set when the sandbox's destroy failed and it may still exist: nothing new starts for the conversation until a
    // destroy succeeds (a microVM's state image must never be used by two instances). The slot and its record are kept.
    unconfirmed: AtomicBool,
    // How often its sandbox stopped, when its worker ends with one that didn't start for an open run: told with that failure.
    stops: std::sync::atomic::AtomicU32,
    // Set while a background teardown retry runs (`retire_later`); it schedules what follows itself.
    retrying: AtomicBool,
    // The turn of held messages in flight and the busy backoff (GW-I-129); never held across I/O.
    turns: held::Turns,
    // Set by the link when the runtime refused the turn in flight as busy; the worker puts it back.
    busy: AtomicBool,
    // Where the task runs, once known (its sandbox's kind, or its task's record): what its notices name.
    backend: Mutex<Option<tqa_types::SandboxBackend>>,
}

impl Slot {
    /// Its sandbox begins to end for `reason`, unless it already did for another.
    fn ends(&self, reason: Teardown) {
        self.ends_for
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert(reason);
    }

    /// The first reason its sandbox began to end for.
    fn ends_for(&self) -> Option<Teardown> {
        *self
            .ends_for
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The lost sandbox is gone and the slot serves its replacement, which hasn't begun to end.
    fn goes_on(&self) {
        *self
            .ends_for
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    fn asked(&self) -> std::sync::MutexGuard<'_, Option<Ask>> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Asks the task's sandbox to go, or only `sandbox`: then it says whether that is still the one here, and leaves
    /// what was asked for the task as it is.
    fn ask(&self, reason: Teardown, sandbox: Option<&str>) -> bool {
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(named) = sandbox
            && handle.as_ref().is_none_or(|handle| handle.id != named)
        {
            return false;
        }
        let mut asked = self.asked();
        if sandbox.is_none() || asked.as_ref().is_none_or(|ask| ask.sandbox.is_some()) {
            *asked = Some(Ask {
                reason,
                sandbox: sandbox.map(str::to_owned),
            });
        }
        true
    }

    /// Whether `sandbox` was asked to go.
    fn is_asked(&self, sandbox: &str) -> bool {
        self.asked().as_ref().is_some_and(|ask| ask.is_for(sandbox))
    }

    /// What was asked, once.
    fn take_ask(&self) -> Option<Ask> {
        self.asked().take()
    }

    fn empty() -> Self {
        Self {
            handle: Mutex::new(None),
            lifecycle: Semaphore::new(1),
            notify: Notify::new(),
            running: AtomicBool::new(false),
            adopted: AtomicBool::new(false),
            ends_for: Mutex::new(None),
            asked: Mutex::new(None),
            refused: std::sync::atomic::AtomicU8::new(0),
            usage: Mutex::new(live_quota::LiveState::default()),
            unconfirmed: AtomicBool::new(false),
            stops: std::sync::atomic::AtomicU32::new(0),
            retrying: AtomicBool::new(false),
            turns: held::Turns::default(),
            busy: AtomicBool::new(false),
            backend: Mutex::new(None),
        }
    }

    /// Where the task runs, as learned; its sandbox's kind first.
    fn backend(&self) -> Option<tqa_types::SandboxBackend> {
        let sandbox = self.handle.lock().ok().and_then(|handle| {
            handle.as_ref().map(|handle| match handle.kind {
                tqa_sandbox::BackendKind::Firecracker => tqa_types::SandboxBackend::Firecracker,
                tqa_sandbox::BackendKind::Docker => tqa_types::SandboxBackend::Docker,
            })
        });
        sandbox.or_else(|| self.backend.lock().ok().and_then(|backend| *backend))
    }

    fn learn_backend(&self, backend: tqa_types::SandboxBackend) {
        if let Ok(mut known) = self.backend.lock() {
            *known = Some(backend);
        }
    }

    /// Whether the sandbox is a microVM (its workspace an image the gateway never reads); `false` without one.
    fn on_microvm(&self) -> bool {
        self.handle.lock().is_ok_and(|handle| {
            handle
                .as_ref()
                .is_some_and(|handle| handle.kind == tqa_sandbox::BackendKind::Firecracker)
        })
    }

    /// Serves nothing: no sandbox, no worker, no turn in flight, and no teardown whose sandbox may still exist
    /// (`unconfirmed`, or a retry running). A switch, a refusal or a busy turn only means something beside a sandbox,
    /// so one left on a slot without one doesn't keep it.
    fn idle(&self) -> bool {
        self.handle.lock().is_ok_and(|handle| handle.is_none())
            && !self.running.load(std::sync::atomic::Ordering::Acquire)
            && !self.unconfirmed.load(std::sync::atomic::Ordering::Acquire)
            && !self.retrying.load(std::sync::atomic::Ordering::Acquire)
            && self.turns.idle()
    }
}

/// A slot the table may drop when it's full: idle, and held by the table alone, so no worker, schedule, start or
/// background teardown is using it. Readers that find no slot (a busy notice, a task accepted while retiring) answer
/// as for an idle one (GW-I-251, GW-U-171).
fn evictable(slot: &Arc<Slot>) -> bool {
    Arc::strong_count(slot) == 1 && slot.idle()
}

/// Why the link refused a sandbox's runtime; the sandbox is retired without a replacement and the owner told why.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum Refused {
    /// Below the protocol floor (ADR-0026): a new sandbox from the same image would be refused again.
    TooOld = 1,
    /// Below the revision the conversation's decision engine needs (ADR-0026's note, ADR-0013).
    EngineTooOld = 2,
    /// The conversation's decision engine is gone or disabled (ADR-0013 point 6), until an administrator restores it.
    EngineGone = 3,
    /// An agent team's lead or member below the revision that marks the gateway's wake (ADR-0026's notes of 2 and
    /// 5 Oct 2026): it would show a wake as the person's words, and a member couldn't read its brief below 12.
    TeamTooOld = 4,
    /// A conversation whose environment declares `desktop`, below the revision that brought it (ADR-0039): it would
    /// run without the `computer` tool its environment was chosen for.
    DesktopTooOld = 5,
}

impl Refused {
    /// Takes the slot's refusal, if any, clearing it.
    fn take(cell: &std::sync::atomic::AtomicU8) -> Option<Self> {
        match cell.swap(0, std::sync::atomic::Ordering::AcqRel) {
            1 => Some(Self::TooOld),
            2 => Some(Self::EngineTooOld),
            3 => Some(Self::EngineGone),
            4 => Some(Self::TeamTooOld),
            5 => Some(Self::DesktopTooOld),
            _ => None,
        }
    }

    /// The owner's notice: its code, text and whether trying again later can help.
    const fn notice(self) -> (tqa_types::ErrorCode, &'static str, bool) {
        match self {
            Self::TooOld => (
                tqa_types::ErrorCode::UnsupportedProtocol,
                "this conversation's environment runs a runtime older than this gateway supports; switch the \
                 environment, or ask an administrator to update its template",
                false,
            ),
            Self::EngineTooOld => (
                tqa_types::ErrorCode::UnsupportedProtocol,
                "this task's decision engine needs runtime revision 9; switch to an environment built on this \
                 version's runtime, or ask an administrator to update the template",
                false,
            ),
            Self::TeamTooOld => (
                tqa_types::ErrorCode::UnsupportedProtocol,
                "this team task needs runtime revision 13 to take its team's messages; switch to an environment \
                 built on this version's runtime, or ask an administrator to update the template",
                false,
            ),
            Self::DesktopTooOld => (
                tqa_types::ErrorCode::UnsupportedProtocol,
                "this task's Desktop environment needs runtime revision 14; ask an administrator to rebuild the \
                 Desktop template's image on this version, or switch the environment",
                false,
            ),
            Self::EngineGone => (
                tqa_types::ErrorCode::DecisionEngineUnavailable,
                "this task's decision engine is no longer available; an administrator must restore or re-enable it; \
                 then send a message to continue",
                true,
            ),
        }
    }
}

/// Owns one backend instance per admitted conversation and resumes durable queued actions on startup.
pub struct SandboxManager {
    config: GatewayConfig,
    backend: Backend,
    services: Services,
    slots: Mutex<HashMap<ConversationId, Arc<Slot>>>,
    /// The sandboxes at work that this start found past their lifetime: they go one at a time.
    overdue: Mutex<overdue::Overdue>,
    /// The messages put back once already, so none costs a third sandbox (GW-I-559).
    put_back: settle::PutBack,
    /// Those that a task's sandbox last ended without taking, whatever became of them (GW-I-870).
    lost: settle::PutBack,
    // Why each task's last start ended, until its next one.
    start_failures: start_failures::StartFailures,
    admission: admission::Queue,
    networks: networks::Sweeper,
    // At most this many live workspace measurements at once, gateway-wide.
    measurements: Arc<Semaphore>,
    /// The running sandboxes' last two resource samples (the Sandboxes page).
    samples: sampler::Samples,
    /// The last two sweep passes, for the leak verdict (the Sandboxes page).
    sweeps: Mutex<verdict::History>,
}

impl SandboxManager {
    /// The microVM backend, as the source of each template's rootfs status (ADR-0032), when microVMs are the configured
    /// backend.
    /// Starts the conversation's sandbox for a workspace files request (ADR-0030 D1): the ordinary admission, then the
    /// worker, which idles it out as usual. The caller has checked the requester may run the conversation.
    ///
    /// # Errors
    /// `429 busy` while it waits for a slot or its workspace; `409 conversation_deleted`; store failures.
    pub(crate) async fn start_for_files(
        self: &Arc<Self>,
        id: &ConversationId,
    ) -> Result<(), GatewayError> {
        self.admit_conversation(id).await?;
        self.schedule(id)
    }

    pub(crate) fn rootfs_source(
        &self,
    ) -> Option<Arc<tqa_sandbox::firecracker::FirecrackerBackend>> {
        // Beside Docker an environment stays offered for Docker workspaces without a rootfs; its microVM readiness is
        // said on Settings › Environments instead (ADR-0006's amendment of 29 Nov 2026).
        (self.config.backend == tqa_types::SandboxBackend::Firecracker)
            .then(|| self.backend.firecracker())
            .flatten()
    }

    pub(crate) fn new(config: GatewayConfig, backend: Backend, services: Services) -> Arc<Self> {
        Arc::new(Self {
            config,
            backend,
            services,
            slots: Mutex::new(HashMap::new()),
            overdue: Mutex::new(overdue::Overdue::default()),
            put_back: settle::PutBack::default(),
            lost: settle::PutBack::default(),
            start_failures: start_failures::StartFailures::default(),
            admission: admission::Queue::default(),
            networks: networks::Sweeper::default(),
            measurements: Arc::new(Semaphore::new(live_quota::CONCURRENT_MEASUREMENTS)),
            samples: sampler::Samples::default(),
            sweeps: Mutex::new(verdict::History::default()),
        })
    }

    /// The microVM backend when it runs here, configured or beside Docker: what builds environments' root
    /// filesystems.
    pub(crate) fn microvm_backend(
        &self,
    ) -> Option<Arc<tqa_sandbox::firecracker::FirecrackerBackend>> {
        self.backend.firecracker()
    }

    /// Whether sandboxes of `backend` can start here, and the bounded reason when not (Settings › Environments).
    ///
    /// # Errors
    /// The reason: `not_configured`, `not_running`, or why microVMs beside Docker didn't connect.
    pub(crate) fn backend_ready(
        &self,
        backend: tqa_types::SandboxBackend,
    ) -> Result<(), &'static str> {
        self.backend
            .ready(backend, self.config.firecracker.is_some())
    }

    /// An environment image's microVM root filesystem status, by its pin: `None` when microVMs don't run here or it
    /// couldn't be read in time.
    pub(crate) async fn rootfs_status(&self, image: &str) -> Option<&'static str> {
        let backend = self.backend.firecracker()?;
        let pin: tqa_sandbox::ImageRef = image.parse().ok()?;
        let status = tokio::time::timeout(self.config.io_timeout(), backend.template_status(&pin))
            .await
            .ok()?
            .ok()?;
        Some(rootfs_code(status))
    }

    /// Whether a build of an environment image's microVM root filesystem is on disk, unverified (placing a new
    /// workspace): `None` when microVMs don't run here or it couldn't be read in time.
    pub(crate) async fn rootfs_built(&self, image: &str) -> Option<bool> {
        let backend = self.backend.firecracker()?;
        let pin: tqa_sandbox::ImageRef = image.parse().ok()?;
        tokio::time::timeout(self.config.io_timeout(), backend.template_built(&pin))
            .await
            .ok()?
            .ok()
    }

    /// Where a task's sandbox runs, as its notices say it: as its slot learned it, else the configured backend (a task
    /// runs on its workspace's backend, recorded on the task).
    pub(crate) fn sandbox_backend(&self, id: &ConversationId) -> tqa_types::SandboxBackend {
        self.slots
            .lock()
            .ok()
            .and_then(|slots| slots.get(id).and_then(|slot| slot.backend()))
            .unwrap_or(self.config.backend)
    }

    /// The time that the sandboxes' delays are counted in.
    pub(crate) fn now(&self) -> std::time::Duration {
        self.services.idle_clock.now()
    }

    fn slot(&self, id: &ConversationId) -> Result<Arc<Slot>, GatewayError> {
        self.slot_within(id, true)
    }

    /// The slot of a sandbox that runs already, found at the start: it has its place whatever the limit says now, which
    /// may have been lowered since. The table is over its limit then, and nothing new gets a slot until it isn't
    /// (GW-I-478).
    fn slot_of_running(&self, id: &ConversationId) -> Result<Arc<Slot>, GatewayError> {
        self.slot_within(id, false)
    }

    fn slot_within(&self, id: &ConversationId, limited: bool) -> Result<Arc<Slot>, GatewayError> {
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        if let Some(slot) = slots.get(id) {
            return Ok(slot.clone());
        }
        let max_live =
            usize::try_from(self.config.sandbox.max_live).map_err(|_| GatewayError::Busy)?;
        if slots.len() >= max_live {
            // A slot no one else holds and that serves nothing (no sandbox, no worker, nothing in flight) is only the
            // map's: a task whose worker ended without a sandbox, waiting, cancelled or deleted. Such slots used to
            // stay until a restart and fill the table, so an admitted task got no worker and stayed "starting"
            // (GW-I-251, GW-U-171).
            slots.retain(|_, slot| !evictable(slot));
        }
        if limited && slots.len() >= max_live {
            return Err(GatewayError::Busy);
        }
        let slot = Arc::new(Slot::empty());
        slots.insert(id.clone(), slot.clone());
        Ok(slot)
    }

    /// `id`'s slot, held so a full table can't drop it, or `None` when the table is full: what `admit` takes before it
    /// records a sandbox, as the admission pass does (`admit_waiting`).
    fn hold_slot(&self, id: uuid::Uuid) -> Result<Option<SlotHold>, GatewayError> {
        let id: ConversationId = id
            .to_string()
            .parse()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        match self.slot(&id) {
            Ok(slot) => Ok(Some(SlotHold(slot))),
            Err(GatewayError::Busy) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Tests only: holds `id`'s slot as a worker or a teardown does, so a full table can't drop it, until the hold is
    /// dropped: a slot table full of slots that serve no sandbox row (PERF-020 on c16).
    ///
    /// # Errors
    /// `429 busy` when the table is full; the slot table unavailable.
    #[cfg(feature = "testing")]
    pub fn hold_slot_for_test(&self, id: &ConversationId) -> Result<SlotHold, GatewayError> {
        self.slot(id).map(SlotHold)
    }

    /// Tests only: whether `hold` is still `id`'s slot in the table.
    #[cfg(feature = "testing")]
    pub fn table_holds_for_test(&self, id: &ConversationId, hold: &SlotHold) -> bool {
        self.slots
            .lock()
            .is_ok_and(|slots| slots.get(id).is_some_and(|slot| Arc::ptr_eq(slot, &hold.0)))
    }

    fn remove_slot(&self, id: &ConversationId, expected: &Arc<Slot>) -> Result<(), GatewayError> {
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        if slots
            .get(id)
            .is_some_and(|slot| Arc::ptr_eq(slot, expected))
        {
            slots.remove(id);
        }
        Ok(())
    }

    /// Asks a live sandbox to retire after its conversation switched environment; without one, nothing runs.
    ///
    /// # Errors
    /// Fails closed if the slot table is unavailable.
    /// An action accepted while the conversation's sandbox retires. Normally the retirement's end starts it; but when
    /// the old sandbox's removal was never confirmed and nothing is retrying it, the worker tries the teardown first,
    /// so the action either starts a new sandbox or fails visibly, instead of waiting for a retirement that never ends.
    pub(crate) fn accepted_while_retiring(
        self: &Arc<Self>,
        id: &ConversationId,
    ) -> Result<(), GatewayError> {
        let stranded = self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(id)
            .is_some_and(|slot| {
                slot.unconfirmed.load(std::sync::atomic::Ordering::Acquire)
                    && !slot.retrying.load(std::sync::atomic::Ordering::Acquire)
            });
        if stranded {
            self.schedule(id)?;
        }
        Ok(())
    }

    /// Asks the task's sandbox to go, for a reason that holds for its next one too.
    ///
    /// # Errors
    /// Fails closed if the slot table is unavailable.
    pub(crate) fn retire_for_switch(
        &self,
        id: &ConversationId,
        reason: Teardown,
    ) -> Result<(), GatewayError> {
        self.ask_to_go(id, None, reason).map(|_| ())
    }

    /// Asks `sandbox` to go, as it was chosen a moment ago: whether it is still the task's. Gone since, or replaced,
    /// nothing is asked, and the task's next one stays (GW-I-593).
    ///
    /// # Errors
    /// Fails closed if the slot table is unavailable.
    fn retire_sandbox(
        &self,
        id: &ConversationId,
        sandbox: &str,
        reason: Teardown,
    ) -> Result<bool, GatewayError> {
        self.ask_to_go(id, Some(sandbox), reason)
    }

    fn ask_to_go(
        &self,
        id: &ConversationId,
        sandbox: Option<&str>,
        reason: Teardown,
    ) -> Result<bool, GatewayError> {
        let slot = self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(id)
            .cloned();
        let asked = slot.is_some_and(|slot| {
            let asked = slot.ask(reason, sandbox);
            if asked {
                // Noted when asked, not when the worker gets to it: a held screen's hand-back says why (GW-I-500).
                crate::screen::teardown_begun(id, reason);
                slot.notify.notify_one();
            }
            asked
        });
        Ok(asked)
    }

    /// Asks the sandbox whose runtime the link refused to retire, without a replacement; its token is revoked, so the
    /// runtime's next dial is refused too and it stops.
    ///
    /// # Errors
    /// Fails closed if the slot table is unavailable.
    pub(crate) fn refuse(&self, id: &ConversationId, refused: Refused) -> Result<(), GatewayError> {
        let slot = self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(id)
            .cloned();
        if let Some(slot) = slot {
            slot.refused
                .store(refused as u8, std::sync::atomic::Ordering::Release);
            slot.notify.notify_one();
        }
        Ok(())
    }

    /// The watchers still running in the task's sandbox, read before it ends without its runtime's word on them (the
    /// lifetime limit, a loss, a gateway start without it), so its task can be told after (GW-I-428). Best effort: a
    /// store failure is logged, never the teardown's.
    pub(super) async fn watched(
        &self,
        id: &ConversationId,
        sandbox: Option<&str>,
        end: crate::watchers::SandboxEnd,
    ) -> Option<crate::watchers::Ended> {
        let read = async {
            let conversation = crate::conversations::uuid(id)?;
            // Told now that none runs, they no longer count as running, though the record may stay for the replacement.
            self.bounded(crate::watchers::end_here(&self.services.pool, conversation))
                .await
        };
        match read.await {
            Ok(watchers) if !watchers.is_empty() => Some(crate::watchers::Ended {
                conversation: id.clone(),
                sandbox: sandbox.map_or_else(
                    || {
                        watchers.first().map_or_else(String::new, |first| {
                            first.started_at.unix_timestamp().to_string()
                        })
                    },
                    str::to_owned,
                ),
                watchers,
                end,
            }),
            Ok(_) => None,
            Err(error) => {
                tracing::warn!(conversation_id = %id, code = error.code(), "a sandbox's running watchers weren't read at its end");
                None
            }
        }
    }

    /// Tells the task its sandbox ended under `watched` (GW-I-428), once the sandbox is going.
    pub(super) fn tell_watched(&self, watched: Option<crate::watchers::Ended>) {
        if let Some(ended) = watched
            && self.services.watchers_ended.send(ended).is_err()
        {
            tracing::warn!(
                "a sandbox's end under its watchers couldn't be told: the gateway is stopping"
            );
        }
    }

    pub(crate) async fn bounded<T>(
        &self,
        future: impl std::future::Future<Output = Result<T, GatewayError>>,
    ) -> Result<T, GatewayError> {
        crate::io::bounded(self.config.io_timeout(), &self.services.cancel, future).await
    }
}

#[cfg(test)]
#[path = "manager/failure_tests.rs"]
mod failure_tests;

#[cfg(test)]
#[path = "manager/reason_tests.rs"]
mod reason_tests;

#[cfg(test)]
#[path = "manager/verdict_tests.rs"]
mod verdict_tests;

#[cfg(test)]
#[path = "manager/slot_tests.rs"]
mod slot_tests;

/// The failure of an environment whose own start failed.
const ENVIRONMENT_FAILED: &str = "environment failed before the runtime started";

/// Maps a backend error for one lifecycle stage to a bounded, secret-free sandbox failure.
fn failure(stage: &'static str) -> impl Fn(tqa_sandbox::SandboxError) -> GatewayError {
    move |error| match error {
        // The environment failed before the runtime ran (the guest init, or an entrypoint Docker can't run): the
        // agent never started, so it's the sandbox's failure, not the runtime's (GW-U-086).
        tqa_sandbox::SandboxError::RuntimeExited {
            code: tqa_sandbox::ENVIRONMENT_FAILED_EXIT,
        } => {
            tracing::warn!(
                stage,
                code = tqa_sandbox::ENVIRONMENT_FAILED_EXIT,
                "the sandbox's environment failed before the runtime started"
            );
            GatewayError::Sandbox {
                stage,
                cause: ENVIRONMENT_FAILED,
            }
        }
        tqa_sandbox::SandboxError::OutOfMemory => GatewayError::SandboxMemory,
        tqa_sandbox::SandboxError::RuntimeExited { code } => GatewayError::RuntimeExited { code },
        // A second death in a row (the first is started once more): a start failure, as an exit without a record was.
        tqa_sandbox::SandboxError::HostDied => GatewayError::RuntimeExited { code: -1 },
        other => {
            if let tqa_sandbox::SandboxError::InvalidSpec { field, reason } = &other {
                // The reason is bounded and names settings, never values; it tells the operator what to change.
                tracing::warn!(stage, field, %reason, "sandbox specification refused");
            }
            if let tqa_sandbox::SandboxError::Preflight(reason) = &other {
                // A fixed text naming the missing capability or setting; without it the operator sees only the cause.
                tracing::error!(stage, reason, "sandbox backend preflight failed");
            }
            GatewayError::Sandbox {
                stage,
                cause: cause(&other),
            }
        }
    }
}

fn cause(error: &tqa_sandbox::SandboxError) -> &'static str {
    use tqa_sandbox::SandboxError;
    match error {
        error if error.lacks_rootfs() => "no root filesystem for the image",
        SandboxError::Preflight(_) => "backend preflight failed",
        SandboxError::ImageNotFound => "image not found",
        SandboxError::ImageDigestMismatch => "image digest mismatch",
        SandboxError::InvalidSpec { .. } => "invalid sandbox specification",
        SandboxError::Backend(_) => "backend operation failed",
        SandboxError::NotFound => "instance not found",
        SandboxError::OffNetwork => "instance has no address on its network",
        SandboxError::RuntimeExited { .. } => "runtime exited",
        SandboxError::OutOfMemory => "out of memory",
        SandboxError::HostDied => "VM host ended before registration",
        SandboxError::RuntimeTooOld { .. } => "runtime image too old",
        SandboxError::Timeout => "deadline exceeded",
        SandboxError::Cancelled => "cancelled",
        SandboxError::Capacity => "network pool exhausted",
    }
}

/// The word for the page behind a sandbox failure's text ([`cause`], [`failure`]). What isn't here says nothing a person
/// could act on, or is tried again (GW-U-326).
const WORDS: [(&str, StartCause); 10] = [
    ("backend operation failed", StartCause::Engine),
    ("backend preflight failed", StartCause::Host),
    ("image not found", StartCause::Image),
    ("no root filesystem for the image", StartCause::Image),
    ("image digest mismatch", StartCause::Image),
    ("invalid sandbox specification", StartCause::Setting),
    ("deadline exceeded", StartCause::Slow),
    (
        "instance has no address on its network",
        StartCause::Network,
    ),
    ("runtime image too old", StartCause::TooOld),
    (ENVIRONMENT_FAILED, StartCause::Environment),
];

/// Why a task's environment didn't start, for its page; none when nothing more is known than its code says.
pub(crate) fn start_cause(error: &GatewayError) -> Option<StartCause> {
    match error {
        GatewayError::Sandbox { cause, .. } => WORDS
            .iter()
            .find(|(text, _)| text == cause)
            .map(|(_, word)| *word),
        GatewayError::SandboxMemory => Some(StartCause::Memory),
        GatewayError::RuntimeExited {
            code: tqa_sandbox::KILLED_EXIT,
        } => Some(StartCause::Killed),
        GatewayError::RuntimeExited {
            code: tqa_sandbox::HISTORY_FULL_EXIT,
        } => Some(StartCause::History),
        // The runtime's own exits (`RuntimeError::exit_code`): its settings, and its start deadline.
        GatewayError::RuntimeExited { code: 2 } => Some(StartCause::AgentSettings),
        GatewayError::RuntimeExited { code: 3 } => Some(StartCause::NoAnswer),
        // Its frame has a code of its own; the list of waiting messages has only this (GW-I-582).
        GatewayError::RuntimeTooOld(_) => Some(StartCause::TooOld),
        _ => None,
    }
}

/// A root filesystem status as the admin API names it.
const fn rootfs_code(status: tqa_sandbox::firecracker::RootfsStatus) -> &'static str {
    use tqa_sandbox::firecracker::RootfsStatus;
    match status {
        RootfsStatus::Ready => "ready",
        RootfsStatus::Missing => "missing",
        RootfsStatus::Outdated => "outdated",
        RootfsStatus::Mismatch => "mismatch",
        RootfsStatus::Foreign => "foreign",
        RootfsStatus::Ambiguous => "ambiguous",
    }
}
