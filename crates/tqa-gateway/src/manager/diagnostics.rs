use super::SandboxManager;
use tqa_sandbox::SandboxError;

#[cfg(test)]
#[path = "diagnostics_tests.rs"]
mod tests;

/// What one check of the runtime image came to. A check that couldn't be asked is no problem of its own (GW-U-341).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Asked {
    Passed,
    Failed,
    /// The engine didn't answer, or there is no image to look at.
    Unknown,
}

impl Asked {
    /// An engine's answer about its image: only what it said counts, never that it didn't answer.
    const fn of(answer: Result<bool, &SandboxError>) -> Self {
        match answer {
            Ok(true) => Self::Passed,
            Err(SandboxError::Backend(_) | SandboxError::Timeout | SandboxError::Cancelled) => {
                Self::Unknown
            }
            Ok(false) | Err(_) => Self::Failed,
        }
    }
}

/// The three checks as readiness answers them. A check that wasn't asked stays `false`, as a page of an earlier version
/// expects, and a `<check>_asked` of `false` beside it says why; an engine that didn't answer about its image is the
/// problem itself, whatever its preflight said a moment before.
fn checks(preflight: bool, image: Asked, revision: Asked) -> serde_json::Value {
    // A missing image has no revision to be too old.
    let revision = if image == Asked::Passed {
        revision
    } else {
        Asked::Unknown
    };
    let answered =
        image != Asked::Unknown && (image != Asked::Passed || revision != Asked::Unknown);
    let mut checks = serde_json::json!({
        "backend_preflight": preflight && answered,
        "image_present": image == Asked::Passed,
        "runtime_revision": revision == Asked::Passed,
    });
    if image == Asked::Unknown {
        checks["image_present_asked"] = false.into();
    }
    if revision == Asked::Unknown {
        checks["runtime_revision_asked"] = false.into();
    }
    checks
}

impl SandboxManager {
    pub(crate) async fn diagnostics(&self) -> serde_json::Value {
        // The configured backend decides readiness; microVMs beside Docker are reported on their own page.
        let microvm = self.config.backend == tqa_types::SandboxBackend::Firecracker;
        let docker = if microvm { None } else { self.backend.docker() };
        let firecracker = if microvm {
            self.backend.firecracker()
        } else {
            None
        };
        let preflight = match (docker, &firecracker) {
            (Some(docker), _) => docker.preflight().await.is_ok(),
            (None, _) => match self.backend.primary() {
                Some(engine) => engine.list().await.is_ok(),
                None => false,
            },
        };
        let image = match (docker, &firecracker, &self.config.image) {
            (Some(docker), _, Some(image)) => {
                Asked::of(docker.image_present(image).await.as_ref().copied())
            }
            // On the microVM backend the runtime image must also have a verified rootfs (images/rootfs). It is read from
            // the storage, so an engine that is away says nothing about it.
            (None, Some(firecracker), Some(image)) => {
                if firecracker.template_ready(image).await.is_ok() {
                    Asked::Passed
                } else {
                    Asked::Failed
                }
            }
            (None, None, Some(_)) => Asked::Passed,
            (_, _, None) => Asked::Failed,
        };
        // The configured image's protocol revision label meets the floor (ADR-0026).
        let revision = match (docker, &self.config.image) {
            (Some(docker), Some(image)) => Asked::of(
                docker
                    .check_runtime_image(image)
                    .await
                    .as_ref()
                    .map(|_| true),
            ),
            (None, Some(_)) => Asked::Passed,
            (_, None) => Asked::Unknown,
        };
        checks(preflight, image, revision)
    }
}
