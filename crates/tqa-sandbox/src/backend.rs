use std::{
    collections::HashSet,
    time::{Duration, SystemTime},
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use tqa_types::ConversationId;

use crate::{ImageRef, ReadinessSource, SandboxError, SandboxSpec};

/// Backend binding, fixed for the lifetime of a conversation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// A hardened Docker Engine container.
    Docker,
    /// A future jailed microVM backend.
    Firecracker,
}

/// One listing of this instance's sandboxes: the readable ones, and from the same listing the engine ids of those whose
/// labels couldn't be read (SBX-U-023). A value, so two listings at once never read each other's.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Listing {
    /// The sandboxes the listing could read.
    pub handles: Vec<SandboxHandle>,
    /// The containers with this instance's labels that it couldn't read.
    pub unreadable: Vec<Unreadable>,
}

/// A container with this instance's labels that a listing couldn't read: its engine id, and the engine's own creation
/// time when the engine gave one, so the sweep says its true age (SBX-U-025).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unreadable {
    /// The engine id.
    pub id: String,
    /// When the engine created it.
    pub created_at: Option<std::time::SystemTime>,
}

/// A backend identity and the immutable conversation binding used for reconciliation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SandboxHandle {
    /// Runtime backend owning the identifier.
    pub kind: BackendKind,
    /// Backend-generated sandbox identifier.
    pub id: String,
    /// Validated conversation binding.
    pub conversation_id: ConversationId,
    /// UTC creation instant sampled once by create.
    pub created_at: SystemTime,
}

/// One bounded sample of cumulative resource accounting.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SandboxStats {
    /// Cumulative CPU time in milliseconds.
    pub cpu_millis: u64,
    /// Current resident memory usage in bytes.
    pub memory_bytes: u64,
    /// Current process count.
    pub pids: u64,
    /// Duration since the recorded creation time.
    pub uptime: Duration,
}

/// Disposable execution boundary; all operations are bounded and destruction is idempotent.
#[async_trait]
pub trait SandboxBackend: Send + Sync {
    /// The backend implemented by this instance.
    fn kind(&self) -> BackendKind;
    /// Creates and starts a sandbox, cleaning up partial creation on failure.
    ///
    /// # Errors
    /// Returns validation, image, backend, timeout or cancellation errors.
    async fn create(
        &self,
        spec: SandboxSpec,
        cancel: CancellationToken,
    ) -> Result<SandboxHandle, SandboxError>;
    /// The runtime protocol revision `image` is labelled with (ADR-0026), read before a sandbox is made from it. `None`
    /// from a backend that can't say.
    ///
    /// # Errors
    /// `ImageNotFound`, `RuntimeTooOld` below the protocol floor, `Preflight` for a missing root filesystem, `InvalidSpec`
    /// for a malformed label, timeout or backend errors.
    async fn image_revision(&self, _image: &ImageRef) -> Result<Option<u16>, SandboxError> {
        Ok(None)
    }
    /// Reads the started sandbox's address on this backend's owned network.
    ///
    /// # Errors
    /// `NotFound` for one that is missing or not running: it is lost. `OffNetwork` for one that runs without an address on
    /// its network. Rejects foreign ones.
    async fn address(&self, handle: &SandboxHandle) -> Result<std::net::IpAddr, SandboxError>;
    /// Waits for registration, failing early on container exit.
    ///
    /// # Errors
    /// Returns `RuntimeExited` with its process code when it exits before registration;
    /// otherwise returns backend, timeout, cancellation or missing-sandbox errors.
    async fn wait_ready(
        &self,
        handle: &SandboxHandle,
        readiness: &dyn ReadinessSource,
        deadline: Duration,
        cancel: CancellationToken,
    ) -> Result<(), SandboxError>;
    /// How a sandbox that is no longer running ended ([`SandboxError::RuntimeExited`] or [`SandboxError::OutOfMemory`]), while
    /// the engine still holds it; none when it runs, is gone, or the backend keeps no such record.
    async fn ended(&self, _handle: &SandboxHandle) -> Option<SandboxError> {
        None
    }
    /// Fetches one bounded resource sample.
    ///
    /// # Errors
    /// Returns missing-sandbox, timeout or backend errors.
    async fn stats(&self, handle: &SandboxHandle) -> Result<SandboxStats, SandboxError>;
    /// Stops and removes a sandbox; an already absent sandbox succeeds.
    ///
    /// # Errors
    /// Returns timeout or backend errors if cleanup could not complete.
    async fn destroy(&self, handle: &SandboxHandle) -> Result<(), SandboxError>;
    /// Lists the labelled sandbox inventory for this gateway instance.
    ///
    /// # Errors
    /// Returns timeout or backend errors. A container whose managed labels are malformed is left out, never an error
    /// (see [`listing`](Self::listing)).
    async fn list(&self) -> Result<Vec<SandboxHandle>, SandboxError>;
    /// The inventory and, from the same listing, the containers it couldn't read: one call, so the sweep counts the
    /// unreadable ones of its own listing, never of another one running at the same time (SBX-U-023). A backend that
    /// reads no labels has none.
    ///
    /// # Errors
    /// As [`list`](Self::list).
    async fn listing(&self) -> Result<Listing, SandboxError> {
        Ok(Listing {
            handles: self.list().await?,
            unreadable: Vec::new(),
        })
    }
    /// The container engine's own networks: every network's subnets, and its gateway addresses (the host's address on
    /// each bridge). An internal egress rule never reaches them (ADR-0035 amendment). A backend without an engine has
    /// none.
    ///
    /// # Errors
    /// Returns timeout or backend errors when the engine can't be asked; the caller then treats them as unknown.
    async fn engine_networks(&self) -> Result<EngineNetworks, SandboxError> {
        Ok(EngineNetworks::default())
    }
}

/// The container engine's networks, as it reports them: subnets in CIDR form (IPv4 and IPv6) and gateway addresses.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EngineNetworks {
    /// Each network's subnets, as the engine writes them (an IPv4 or IPv6 network with its prefix).
    pub subnets: Vec<String>,
    /// Each network's gateway address: the host's own address on that network.
    pub gateways: Vec<std::net::IpAddr>,
}

/// Inventory differences; deciding to destroy or mark interrupted belongs to the gateway.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reconciliation {
    /// Live sandboxes absent from the gateway inventory.
    pub orphans: Vec<SandboxHandle>,
    /// Gateway records absent from the live backend inventory.
    pub missing: Vec<SandboxHandle>,
}

/// Computes differences by backend and identifier, preserving input order and making no I/O.
#[must_use]
pub fn reconcile(known: &[SandboxHandle], live: &[SandboxHandle]) -> Reconciliation {
    let identities = |handles: &[SandboxHandle]| {
        handles
            .iter()
            .map(|handle| (handle.kind, handle.id.clone()))
            .collect::<HashSet<_>>()
    };
    let known_ids = identities(known);
    let live_ids = identities(live);
    Reconciliation {
        orphans: live
            .iter()
            .filter(|handle| !known_ids.contains(&(handle.kind, handle.id.clone())))
            .cloned()
            .collect(),
        missing: known
            .iter()
            .filter(|handle| !live_ids.contains(&(handle.kind, handle.id.clone())))
            .cloned()
            .collect(),
    }
}
