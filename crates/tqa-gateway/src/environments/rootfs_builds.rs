//! The microVM root filesystems the gateway builds (ADR-0006's amendment of 29 Nov 2026): an administrator asks on
//! Settings › Environments, and every offered environment whose root filesystem isn't ready is built in the
//! background, one at a time (each one exports and packs a whole image), through the microVM backend's own builder.
//! What is building, and what failed, is held here for the page; what is ready is read from the builds themselves.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use crate::app::State;

/// One environment image's build, by its pin, while it runs or after it failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Build {
    Building,
    Failed,
}

/// The builds this gateway runs, and their one-at-a-time turn.
#[derive(Default)]
pub(crate) struct RootfsBuilds {
    builds: Mutex<HashMap<String, Build>>,
    turn: tokio::sync::Mutex<()>,
}

impl RootfsBuilds {
    /// The build of the image pinned as `image`, when one runs or failed since this gateway started.
    pub(crate) fn of(&self, image: &str) -> Option<Build> {
        self.builds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(image)
            .copied()
    }

    /// Marks `image` building unless it already is; answers whether this call started it.
    fn claim(&self, image: &str) -> bool {
        let mut builds = self.builds.lock().unwrap_or_else(PoisonError::into_inner);
        if builds.get(image) == Some(&Build::Building) {
            return false;
        }
        builds.insert(image.to_owned(), Build::Building);
        true
    }

    fn finish(&self, image: &str, built: bool) {
        let mut builds = self.builds.lock().unwrap_or_else(PoisonError::into_inner);
        if built {
            builds.remove(image);
        } else {
            builds.insert(image.to_owned(), Build::Failed);
        }
    }
}

/// Starts a build for every offered environment whose microVM root filesystem isn't ready and isn't building; answers
/// how many were started. Nothing starts while microVMs don't run here.
pub(crate) async fn start_missing(state: &Arc<State>) -> usize {
    let Some(backend) = state.manager.microvm_backend() else {
        return 0;
    };
    let snapshot = state.settings.current();
    let mut started = 0;
    for template in super::listed(&snapshot) {
        let image = template.environment().digest.clone();
        let Ok(pin) = image.parse::<tqa_sandbox::ImageRef>() else {
            continue;
        };
        let ready = tokio::time::timeout(state.config.io_timeout(), backend.template_status(&pin))
            .await
            .ok()
            .and_then(Result::ok)
            == Some(tqa_sandbox::firecracker::RootfsStatus::Ready);
        if ready || !state.rootfs_builds.claim(&image) {
            continue;
        }
        started += 1;
        let (owned, backend) = (Arc::clone(state), Arc::clone(&backend));
        state.tasks.spawn(async move {
            let built = build_one(&owned, &backend, &pin).await;
            owned.rootfs_builds.finish(&image, built);
        });
    }
    started
}

/// One build in its turn, bounded and cancelled with the gateway; a failure is logged with its code, never content.
async fn build_one(
    state: &State,
    backend: &tqa_sandbox::firecracker::FirecrackerBackend,
    image: &tqa_sandbox::ImageRef,
) -> bool {
    let _turn = state.rootfs_builds.turn.lock().await;
    let files = match tqa_sandbox::docker::DockerImageFiles::from_defaults(
        state.config.io_timeout(),
        state.config.sandbox.network.clone(),
    ) {
        Ok(files) => files,
        Err(error) => {
            tracing::warn!(
                code = error.code(),
                "a microVM root filesystem couldn't be built: no engine"
            );
            return false;
        }
    };
    let built = tokio::select! {
        biased;
        () = state.cancel.cancelled() => return false,
        built = tokio::time::timeout(
            tqa_sandbox::firecracker::ROOTFS_BUILD_TIMEOUT + state.config.io_timeout(),
            backend.build_rootfs(&files, image),
        ) => built,
    };
    match built {
        Ok(Ok(_)) => true,
        Ok(Err(error)) => {
            tracing::warn!(
                code = error.code(),
                "a microVM root filesystem build failed"
            );
            false
        }
        Err(_) => {
            tracing::warn!("a microVM root filesystem build ran out of time");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Build, RootfsBuilds};

    // TEST: GW-U-243
    #[test]
    fn gw_u_243_a_build_runs_once_and_a_failed_one_can_be_asked_again() {
        let builds = RootfsBuilds::default();
        assert!(builds.claim("sha256:a"));
        assert!(!builds.claim("sha256:a"), "one build of an image at a time");
        assert_eq!(builds.of("sha256:a"), Some(Build::Building));
        builds.finish("sha256:a", false);
        assert_eq!(builds.of("sha256:a"), Some(Build::Failed));
        assert!(builds.claim("sha256:a"), "a failed build is asked again");
        builds.finish("sha256:a", true);
        assert_eq!(
            builds.of("sha256:a"),
            None,
            "a finished build is read from disk"
        );
        assert_eq!(builds.of("sha256:b"), None);
    }
}
