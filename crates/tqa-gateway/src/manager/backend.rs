//! The sandbox engines (ADR-0006, and its amendment of 29 Nov 2026): Docker's, and the microVMs' when the installation
//! has a `[firecracker]` section, side by side. Each sandbox is created, watched and removed by the engine of its own
//! kind; a listing covers both. The configured backend must connect for the gateway to start; microVMs beside Docker
//! are optional, and a failed connect leaves the reason for the page that offers them.
use crate::{GatewayConfig, GatewayError};
use std::sync::{Arc, PoisonError, RwLock};
use tqa_sandbox::{
    BackendKind, SandboxBackend,
    docker::{DockerBackend, DockerBackendConfig},
    firecracker::FirecrackerBackend,
};

/// One listing of every engine (see [`Backend::listing`]).
#[derive(Debug, Default)]
pub(crate) struct Listed {
    pub handles: Vec<tqa_sandbox::SandboxHandle>,
    pub unreadable: Vec<tqa_sandbox::Unreadable>,
    /// The kinds whose sandboxes weren't listed: unknown, not gone.
    pub unlisted: Vec<BackendKind>,
}

pub(crate) struct Backend {
    /// A test's one engine, serving both kinds.
    injected: Option<Arc<dyn SandboxBackend>>,
    docker: Option<Arc<DockerBackend>>,
    firecracker: RwLock<Option<Arc<FirecrackerBackend>>>,
    /// Why microVMs beside Docker didn't connect at start: the bounded reason, for the readiness the page shows.
    firecracker_unready: RwLock<Option<&'static str>>,
}

impl Backend {
    pub fn injected(engine: Arc<dyn SandboxBackend>) -> Self {
        Self {
            injected: Some(engine),
            docker: None,
            firecracker: RwLock::new(None),
            firecracker_unready: RwLock::new(None),
        }
    }

    pub async fn connect(config: &GatewayConfig) -> Result<Self, GatewayError> {
        match config.backend {
            tqa_types::SandboxBackend::Docker => {}
            tqa_types::SandboxBackend::Firecracker => {
                return Self::configured_firecracker(config).await;
            }
            _ => {
                return Err(GatewayError::Configuration(
                    "runtime backend is not implemented",
                ));
            }
        }
        let options = docker_options(config)?;
        let docker = Arc::new(
            DockerBackend::connect(options)
                .await
                .map_err(super::failure("configure"))?,
        );
        let backend = Self {
            injected: None,
            docker: Some(docker),
            firecracker: RwLock::new(None),
            firecracker_unready: RwLock::new(None),
        };
        if config.firecracker.is_some() {
            backend.connect_beside(config).await;
        }
        Ok(backend)
    }

    /// Connects microVMs beside Docker: makes their network when the gateway owns it, then the backend with its
    /// preflight. A failure is logged and kept as the reason; Docker's sandboxes run on regardless.
    pub async fn connect_beside(&self, config: &GatewayConfig) {
        let reason = match self.beside(config).await {
            Ok(backend) => {
                *self
                    .firecracker
                    .write()
                    .unwrap_or_else(PoisonError::into_inner) = Some(backend);
                tracing::info!("microVMs run beside Docker's sandboxes");
                None
            }
            Err(error) => {
                let reason = unready(&error);
                tracing::warn!(
                    reason,
                    code = error.code(),
                    "microVMs beside Docker are not ready"
                );
                Some(reason)
            }
        };
        *self
            .firecracker_unready
            .write()
            .unwrap_or_else(PoisonError::into_inner) = reason;
    }

    async fn beside(
        &self,
        config: &GatewayConfig,
    ) -> Result<Arc<FirecrackerBackend>, tqa_sandbox::SandboxError> {
        let settings = config
            .firecracker
            .as_ref()
            .ok_or(tqa_sandbox::SandboxError::Preflight(
                "microVMs need a [firecracker] section",
            ))?;
        let docker = self
            .docker
            .as_ref()
            .ok_or(tqa_sandbox::SandboxError::Preflight(
                "microVMs beside Docker need the Docker backend",
            ))?;
        let mut options = settings.backend.clone();
        if settings.own_network {
            // An agent in a microVM must never come from an address that may say whose request it is (GW-I-472).
            let proxies: Vec<_> = config
                .trusted_proxies
                .iter()
                .filter_map(|proxy| proxy.cidr())
                .collect();
            options.gateway_address = docker
                .ensure_vm_network(&options.network, settings.subnet, &proxies)
                .await?;
        }
        options.operation_timeout = config.io_timeout();
        options.create_budget = config.sandbox.create_budget();
        Ok(Arc::new(FirecrackerBackend::connect(options).await?))
    }

    /// The microVM backend (ADR-0006), as the configured backend; it refuses to start unless its host preflight passes.
    async fn configured_firecracker(config: &GatewayConfig) -> Result<Self, GatewayError> {
        let settings = config
            .firecracker
            .as_ref()
            .ok_or(GatewayError::Configuration(
                "runtime.backend = \"firecracker\" requires a [firecracker] section",
            ))?;
        if settings.workspace_bytes_set {
            // Named keys only; the value is the operator's and harmless, but the message is fixed text.
            tracing::warn!(
                "[firecracker] workspace_bytes is deprecated: new workspace images are sized from the workspace quota \
                 (workspaces.quota_bytes) plus ext4 metadata, and existing images keep their size"
            );
        }
        let mut options = settings.backend.clone();
        options.operation_timeout = config.io_timeout();
        options.create_budget = config.sandbox.create_budget();
        // A starved engine answering one call late must not stop the gateway for good: the connect is repeated on a
        // timeout only; a refusal still stops start-up at once (GW-U-071).
        // Each attempt's engine calls, its container creates included, end within what is left of the start-up budget.
        let backend = crate::startup::retry_timeouts(config.sandbox.startup_budget(), |left| {
            let mut options = options.clone();
            options.operation_timeout = options.operation_timeout.min(left);
            options.create_timeout = options.create_timeout.min(left);
            FirecrackerBackend::connect(options)
        })
        .await
        .map_err(startup_refusal)?;
        Ok(Self {
            injected: None,
            docker: None,
            firecracker: RwLock::new(Some(Arc::new(backend))),
            firecracker_unready: RwLock::new(None),
        })
    }

    /// The Docker backend, when it runs here (never for an injected test engine).
    pub fn docker(&self) -> Option<&Arc<DockerBackend>> {
        self.docker.as_ref()
    }

    /// The microVM backend, when it runs here (never for an injected test engine).
    pub fn firecracker(&self) -> Option<Arc<FirecrackerBackend>> {
        self.firecracker
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn firecracker_unready(&self) -> Option<&'static str> {
        *self
            .firecracker_unready
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether sandboxes of `backend` can start here; `configured` says whether the installation has a
    /// `[firecracker]` section. A test's engine serves Docker, and microVMs when the section is there.
    ///
    /// # Errors
    /// The bounded reason: `not_configured`, `not_running`, or why microVMs beside Docker didn't connect.
    pub fn ready(
        &self,
        backend: tqa_types::SandboxBackend,
        configured: bool,
    ) -> Result<(), &'static str> {
        let microvm = backend == tqa_types::SandboxBackend::Firecracker;
        if microvm && !configured {
            return Err("not_configured");
        }
        if self.injected.is_some() {
            return Ok(());
        }
        let running = if microvm {
            self.firecracker().is_some()
        } else {
            self.docker.is_some()
        };
        if running {
            return Ok(());
        }
        let reason = microvm.then(|| self.firecracker_unready()).flatten();
        Err(reason.unwrap_or("not_running"))
    }

    /// The engine for sandboxes of `kind`.
    ///
    /// # Errors
    /// A sandbox failure naming the backend that doesn't run here.
    pub fn of(&self, kind: BackendKind) -> Result<Arc<dyn SandboxBackend>, GatewayError> {
        if let Some(engine) = &self.injected {
            return Ok(engine.clone());
        }
        match kind {
            BackendKind::Docker => self
                .docker
                .clone()
                .map(|docker| docker as Arc<dyn SandboxBackend>)
                .ok_or(GatewayError::Sandbox {
                    stage: "create",
                    cause: "Docker sandboxes don't run on this installation",
                }),
            BackendKind::Firecracker => self
                .firecracker()
                .map(|backend| backend as Arc<dyn SandboxBackend>)
                .ok_or(GatewayError::Sandbox {
                    stage: "create",
                    cause: "microVMs aren't ready on this computer",
                }),
        }
    }

    /// Every engine that runs here, each once: a listing or a sweep covers them all.
    pub fn engines(&self) -> Vec<Arc<dyn SandboxBackend>> {
        if let Some(engine) = &self.injected {
            return vec![engine.clone()];
        }
        let mut engines: Vec<Arc<dyn SandboxBackend>> = Vec::with_capacity(2);
        if let Some(docker) = &self.docker {
            engines.push(docker.clone());
        }
        if let Some(backend) = self.firecracker() {
            engines.push(backend);
        }
        engines
    }

    /// Every engine's listing, with the containers each couldn't read, in one, and the kinds left out: microVMs beside
    /// Docker whose engine didn't connect or couldn't be listed now. Their sandboxes are unknown, never taken as gone,
    /// and Docker's are never held up by them; the configured backend's failure fails the listing.
    ///
    /// # Errors
    /// The configured backend's engine error.
    pub async fn listing(&self) -> Result<Listed, tqa_sandbox::SandboxError> {
        let mut all = Listed::default();
        if let Some(engine) = &self.injected {
            let listing = engine.listing().await?;
            all.handles = listing.handles;
            all.unreadable = listing.unreadable;
            return Ok(all);
        }
        if let Some(docker) = &self.docker {
            let listing = docker.listing().await?;
            all.handles.extend(listing.handles);
            all.unreadable.extend(listing.unreadable);
        }
        match self.firecracker() {
            Some(backend) => match backend.listing().await {
                Ok(listing) => {
                    all.handles.extend(listing.handles);
                    all.unreadable.extend(listing.unreadable);
                }
                // The configured backend: its failure is the listing's.
                Err(error) if self.docker.is_none() => return Err(error),
                Err(error) => {
                    tracing::warn!(
                        code = error.code(),
                        "microVMs beside Docker couldn't be listed; left out this time"
                    );
                    all.unlisted.push(BackendKind::Firecracker);
                }
            },
            None if self.firecracker_unready().is_some() => {
                all.unlisted.push(BackendKind::Firecracker);
            }
            None => {}
        }
        Ok(all)
    }

    /// The engine whose container engine answers for both: Docker's when it runs, else the microVMs'.
    pub fn primary(&self) -> Option<Arc<dyn SandboxBackend>> {
        self.engines().into_iter().next()
    }
}

/// Why microVMs beside Docker aren't ready, as the page names it: what the host or the installation lacks.
fn unready(error: &tqa_sandbox::SandboxError) -> &'static str {
    match error {
        tqa_sandbox::SandboxError::Preflight(reason) => {
            let reason = *reason;
            if reason.contains("/dev/kvm") {
                "kvm"
            } else if reason.contains("VM host image") {
                "vmm_image"
            } else if reason.contains("/dev/net/tun") {
                "tun"
            } else if reason.contains("kernel") {
                "kernel"
            } else if reason.contains("network") || reason.contains("gateway") {
                "network"
            } else if reason.contains("ACL") || reason.contains("storage") {
                "storage"
            } else {
                "other"
            }
        }
        tqa_sandbox::SandboxError::InvalidSpec { .. } => "settings",
        tqa_sandbox::SandboxError::Timeout => "engine",
        tqa_sandbox::SandboxError::Capacity => "network",
        _ => "other",
    }
}

/// The Docker backend's settings: operations bounded like every other gateway I/O, teardown by the backend's own
/// longer bound (the stop's grace plus a loaded daemon), so a slow removal is not reported as a failed retire.
///
/// # Errors
/// A configuration the backend refuses.
pub(super) fn docker_options(config: &GatewayConfig) -> Result<DockerBackendConfig, GatewayError> {
    let mut options = DockerBackendConfig::new(&config.sandbox.network, &config.storage_root)
        .map_err(super::failure("configure"))?;
    options.network = config.sandbox.network_mode;
    // A configuration from before per-sandbox networks has no container name; stop here, naming the key, not later
    // as an unexplained preflight failure (docs: upgrade notes).
    if options.network == tqa_sandbox::docker::NetworkMode::Internal
        && config.sandbox.gateway_container.is_none()
    {
        return Err(GatewayError::Configuration(
            "per-sandbox networks need [sandbox] gateway_container, the gateway's container name (compose: tqa-gateway)",
        ));
    }
    options
        .set_sandbox_network(
            config.sandbox.network_pool,
            config.sandbox.gateway_container.clone(),
        )
        .map_err(|_| GatewayError::Configuration("invalid sandbox gateway_container"))?;
    options.operation_timeout = config.io_timeout();
    options.create_budget = config.sandbox.create_budget();
    Ok(options)
}

/// How a backend connect that start-up gave up on is reported: an engine that never answered in time is named in
/// plain words, with what to do (GW-U-123); any other failure keeps its own cause.
fn startup_refusal(error: tqa_sandbox::SandboxError) -> GatewayError {
    match error {
        tqa_sandbox::SandboxError::Timeout => GatewayError::Sandbox {
            stage: "configure",
            cause: "the container engine did not answer in time while the gateway started; it is likely \
                    overloaded, so start the gateway again when the host is less busy",
        },
        other => super::failure("configure")(other),
    }
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod tests;
