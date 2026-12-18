//! The microVM root filesystems the gateway builds (ADR-0006's amendment of 29 Nov 2026): an administrator asks on
//! Settings › Environments, or tasks start in microVMs here (read at the gateway's start, after an environment is
//! written), and every enabled environment whose root filesystem isn't ready is built in the background, one at a time
//! (each one exports and packs a whole image), through the microVM backend's own builder.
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

/// The pins of every enabled environment's image (offered or still waiting for its check) that can run in a microVM:
/// the Desktop runs only in Docker, so it never gets a root filesystem.
fn enabled_images(state: &State) -> Vec<String> {
    let snapshot = state.settings.current();
    let mut images: Vec<String> = snapshot
        .templates
        .iter()
        .filter(|stored| stored.enabled && !super::desktop(&stored.template))
        .map(|stored| stored.template.environment().digest.clone())
        .filter(|image| !image.is_empty())
        .collect();
    images.sort();
    images.dedup();
    images
}

/// Starts a build for every enabled environment whose microVM root filesystem isn't ready and isn't building (read
/// in parallel, each read bounded); answers how many were started. Nothing starts while microVMs don't run here.
pub(crate) async fn start_missing(state: &Arc<State>) -> usize {
    if state.manager.microvm_backend().is_none() {
        return 0;
    }
    let images = enabled_images(state);
    let statuses = futures::future::join_all(
        images
            .iter()
            .map(|image| state.manager.rootfs_status(image)),
    )
    .await;
    let missing = images
        .into_iter()
        .zip(statuses)
        .filter(|(_, status)| *status != Some("ready"))
        .map(|(image, _)| image)
        .collect();
    start(state, missing)
}

/// Starts a build for each of `images` that isn't building already; answers how many were started.
pub(crate) fn start(state: &Arc<State>, images: Vec<String>) -> usize {
    let Some(backend) = state.manager.microvm_backend() else {
        return 0;
    };
    let mut started = 0;
    for image in images {
        let Ok(pin) = image.parse::<tqa_sandbox::ImageRef>() else {
            continue;
        };
        if !state.rootfs_builds.claim(&image) {
            continue;
        }
        started += 1;
        let (owned, backend) = (Arc::clone(state), Arc::clone(&backend));
        state.tasks.spawn(async move {
            // Marked failed unless the build finished: a panic or the gateway's stop never leaves it "building".
            let mut finishing = Finishing {
                state: Arc::clone(&owned),
                image,
                built: false,
            };
            finishing.built = build_one(&owned, &backend, &pin).await;
        });
    }
    started
}

/// Ends a build's mark when its task ends, however it ends.
struct Finishing {
    state: Arc<State>,
    image: String,
    built: bool,
}

impl Drop for Finishing {
    fn drop(&mut self) {
        self.state.rootfs_builds.finish(&self.image, self.built);
    }
}

/// Where tasks start in microVMs ([`microvms_used`]), builds what their environments lack, in the background: at the
/// gateway's start (a VM host image upgrade makes every build outdated) and after an environment is written.
///
/// [`microvms_used`]: crate::workspaces::backend::microvms_used
pub(crate) fn when_microvms_are_used(state: &Arc<State>) {
    if state.manager.microvm_backend().is_none() {
        return;
    }
    let owned = Arc::clone(state);
    state.tasks.spawn(async move {
        let used = crate::io::bounded(owned.config.io_timeout(), &owned.cancel, async {
            let mut connection = owned.pool.acquire().await?;
            crate::workspaces::backend::microvms_used(&mut connection, owned.config.backend).await
        })
        .await;
        match used {
            Ok(true) => {
                let started = start_missing(&owned).await;
                if started > 0 {
                    tracing::info!(started, "microVM root filesystems are being built");
                }
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    "whether tasks start in microVMs couldn't be read"
                );
            }
        }
    });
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
    // Each step of a build is bounded on its own (the export and the pack by the build's bound, every engine call by
    // the operation bound); a build the gateway's stop interrupts leaves its work directory to the next build's sweep.
    let built = tokio::select! {
        biased;
        () = state.cancel.cancelled() => return false,
        built = backend.build_rootfs(&files, image) => built,
    };
    match built {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!(
                code = error.code(),
                "a microVM root filesystem build failed"
            );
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
