use super::SandboxManager;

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
            (Some(docker), _, Some(image)) => docker.image_present(image).await.unwrap_or(false),
            // On the microVM backend the runtime image must also have a verified rootfs (images/rootfs).
            (None, Some(firecracker), Some(image)) => {
                firecracker.template_ready(image).await.is_ok()
            }
            (None, None, Some(_)) => true,
            (_, _, None) => false,
        };
        // The configured image's protocol revision label meets the floor (ADR-0026).
        let revision = match (docker, &self.config.image) {
            (Some(docker), Some(image)) => docker.check_runtime_image(image).await.is_ok(),
            (None, Some(_)) => true,
            (_, None) => false,
        };
        serde_json::json!({"backend_preflight":preflight,"image_present":image,"runtime_revision":revision})
    }
}
