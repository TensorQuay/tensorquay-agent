//! The microVM root filesystems the gateway builds (ADR-0006's amendment of 29 Nov 2026): an administrator asks on
//! Settings › Environments, or tasks start in microVMs here (read at the gateway's start, after an environment is
//! written), and every enabled environment whose root filesystem isn't ready is built in the background, one at a time
//! (each one exports and packs a whole image), through the microVM backend's own builder.
//! What is building, and what failed, is held here for the page; what is ready is read from the builds themselves.
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::app::State;

/// One environment image's build, by its pin, while it runs or after it failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Build {
    Building,
    Failed,
}

/// The longest a look for what is missing keeps tasks waiting: one that can't end (the engine is away) doesn't hold
/// them for ever, and their starts then say what is wrong.
const LOOK_BOUND: Duration = Duration::from_mins(1);

/// The builds this gateway runs, and their one-at-a-time turn.
#[derive(Default)]
pub(crate) struct RootfsBuilds {
    /// The looks for what is missing that go on now, by when each began ([`Look`]).
    looks: Mutex<Vec<Instant>>,
    /// The gateway is starting: its line serves already, and its first look hasn't begun (GW-I-756).
    starting: AtomicBool,
    builds: Mutex<HashMap<String, Build>>,
    turn: tokio::sync::Mutex<()>,
}

impl RootfsBuilds {
    /// For a gateway that starts, until [`started`].
    pub(crate) fn at_start() -> Self {
        Self {
            starting: AtomicBool::new(true),
            ..Self::default()
        }
    }

    /// The build of the image pinned as `image`, when one runs or failed since this gateway started.
    pub(crate) fn of(&self, image: &str) -> Option<Build> {
        self.builds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(image)
            .copied()
    }

    /// Whether `image`'s build runs or waits its turn.
    pub(crate) fn building(&self, image: &str) -> bool {
        self.of(image) == Some(Build::Building)
    }

    /// The images whose builds run or wait their turn.
    pub(crate) fn under_way(&self) -> Vec<String> {
        self.builds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, build)| **build == Build::Building)
            .map(|(image, _)| image.clone())
            .collect()
    }

    /// Whether the gateway is still looking which builds are missing, or hasn't begun to.
    pub(crate) fn looking(&self) -> bool {
        self.starting.load(Ordering::SeqCst) || self.looking_at(Instant::now())
    }

    fn looking_at(&self, now: Instant) -> bool {
        self.looks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|since| now.duration_since(*since) < LOOK_BOUND)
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
    let told = futures::future::join_all(images.iter().map(|image| async {
        let status = state.manager.rootfs_status(image).await;
        // The file system wasn't read in time: its manifest alone says whether this VM host's image made it.
        let current = match status {
            Some(_) => None,
            None => state.manager.rootfs_current(image).await,
        };
        lacking(status, current)
    }))
    .await;
    let missing = images
        .into_iter()
        .zip(told)
        .filter_map(|(image, lacking)| lacking.then_some(image))
        .collect();
    start(state, missing)
}

/// Whether a build is lacking, by what was told of it in time: its `status`, or without one whether it is `current`. No
/// answer at all says nothing: a slow disk after a restart would have tasks wait for builds that are there (GW-U-356).
fn lacking(status: Option<&str>, current: Option<bool>) -> bool {
    status.map_or(current == Some(false), |status| status != "ready")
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
        ended(&self.state, &self.image, self.built);
    }
}

/// A build ended, well or not: what waited for it goes on (GW-I-745), and the environments it was for are checked
/// again where a file system is part of the check (GW-I-750).
fn ended(state: &Arc<State>, image: &str, built: bool) {
    state.rootfs_builds.finish(image, built);
    state.manager.nudge_admission();
    if state.cancel.is_cancelled() {
        return;
    }
    let (owned, image) = (Arc::clone(state), image.to_owned());
    state.tasks.spawn(async move {
        if let Err(error) = check_again(&owned, &image, built).await {
            tracing::warn!(
                code = error.code(),
                "the environments of a microVM build couldn't be checked again"
            );
        }
    });
}

/// Queues the checks of `image`'s environments again: after a failed build those that passed while it ran, after a
/// good one those that were refused for want of it. Beside Docker a file system is no part of the check.
async fn check_again(
    state: &Arc<State>,
    image: &str,
    built: bool,
) -> Result<(), crate::GatewayError> {
    if state.config.backend != tqa_types::SandboxBackend::Firecracker {
        return Ok(());
    }
    let queued = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        crate::settings::lock(&mut transaction).await?;
        let queued = sqlx::query!(
            "UPDATE templates SET checked_version=NULL WHERE image=$1 AND checked_version IS NOT NULL \
             AND CASE WHEN $2 THEN check_reason LIKE 'rootfs_%' ELSE check_state='verified' END",
            image,
            built
        )
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if queued > 0 {
            // The bump installs a snapshot, which wakes the checker.
            crate::settings::bump(&mut transaction).await?;
        }
        transaction.commit().await?;
        Ok(queued)
    })
    .await?;
    if queued > 0 {
        state
            .settings
            .refresh(&state.pool, state.config.io_timeout(), &state.cancel)
            .await?;
    }
    Ok(())
}

/// The gateway's start is over, its first look begun if there is one: from now on only a look or a build keeps tasks waiting.
pub(crate) fn started(state: &State) {
    state.rootfs_builds.starting.store(false, Ordering::SeqCst);
    state.manager.nudge_admission();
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
    let looking = look(state);
    state.tasks.spawn(async move {
        let _looking = looking;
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
    // Each step of a build is bounded on its own (the export and the pack by the build's bound, the small steps by
    // theirs, every other engine call by the operation bound); a build the gateway's stop interrupts leaves its work directory to the next build's sweep.
    let built = tokio::select! {
        biased;
        () = state.cancel.cancelled() => return false,
        built = once_more(|| backend.build_rootfs(&files, image)) => built,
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

/// `build`'s outcome, tried a second time where the first ended in a timeout: a busy disk or engine passes, and tasks
/// wait for this build, which nobody else would start again (GW-U-355). Twice at most, and never after another failure.
async fn once_more<T, F>(mut build: impl FnMut() -> F) -> Result<T, tqa_sandbox::SandboxError>
where
    F: Future<Output = Result<T, tqa_sandbox::SandboxError>>,
{
    match build().await {
        Err(tqa_sandbox::SandboxError::Timeout) => {
            tracing::warn!("a microVM root filesystem build timed out; it is tried once more");
            build().await
        }
        outcome => outcome,
    }
}

/// A look for what is missing, from when it is asked for until it has claimed its builds.
pub(crate) struct Look {
    state: Arc<State>,
    since: Instant,
}

/// Until the answer is dropped (or [`LOOK_BOUND`] has passed), a task whose file system isn't there waits: whether it
/// will be built isn't known yet (GW-I-746).
pub(crate) fn look(state: &Arc<State>) -> Look {
    let since = Instant::now();
    state
        .rootfs_builds
        .looks
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(since);
    Look {
        state: Arc::clone(state),
        since,
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        let mut looks = self
            .state
            .rootfs_builds
            .looks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = looks.iter().position(|since| *since == self.since) {
            looks.swap_remove(at);
        }
        drop(looks);
        self.state.manager.nudge_admission();
    }
}

/// What a test says of an image's build ([`crate::Gateway::microvm_build`]).
#[cfg(feature = "testing")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MicrovmBuild {
    /// It runs, or waits behind another.
    Begun,
    /// It ended well.
    Built,
    /// It failed.
    Failed,
}

#[cfg(feature = "testing")]
pub(crate) fn mark(state: &Arc<State>, image: &str, build: MicrovmBuild) {
    match build {
        MicrovmBuild::Begun => {
            state.rootfs_builds.claim(image);
        }
        MicrovmBuild::Built => ended(state, image, true),
        MicrovmBuild::Failed => ended(state, image, false),
    }
}

#[cfg(test)]
mod tests {
    use super::{Build, LOOK_BOUND, RootfsBuilds, lacking, once_more};
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };
    use tqa_sandbox::SandboxError;

    /// How often a build with these outcomes is tried, and whether it ends well.
    async fn tried(outcomes: [Result<(), SandboxError>; 2]) -> (usize, bool) {
        let tries = Cell::new(0);
        let outcome = once_more(|| {
            let next = outcomes.get(tries.get()).cloned();
            tries.set(tries.get() + 1);
            async { next.unwrap_or(Err(SandboxError::NotFound)) }
        })
        .await;
        (tries.get(), outcome.is_ok())
    }

    // TEST: GW-U-355
    #[tokio::test]
    async fn gw_u_355_a_build_that_times_out_is_tried_once_more_and_no_other() {
        let timeout = || Err(SandboxError::Timeout);
        let refused = Err(SandboxError::Preflight("the rootfs build step failed"));
        assert_eq!(tried([Ok(()), Ok(())]).await, (1, true));
        assert_eq!(tried([timeout(), Ok(())]).await, (2, true));
        // The trouble that never stops: it ends, as failed.
        assert_eq!(tried([timeout(), timeout()]).await, (2, false));
        assert_eq!(tried([refused, Ok(())]).await, (1, false));
    }

    // TEST: GW-U-356
    #[test]
    fn gw_u_356_no_answer_isnt_a_missing_file_system() {
        assert!(!lacking(Some("ready"), None));
        for status in ["missing", "outdated", "mismatch"] {
            assert!(lacking(Some(status), None), "{status}");
        }
        // A slow disk after a restart: its bytes weren't read in time, its manifest was.
        assert!(!lacking(None, Some(true)));
        assert!(lacking(None, Some(false)));
        assert!(!lacking(None, None), "nothing was told");
    }

    // TEST: GW-U-354
    #[test]
    fn gw_u_354_a_look_that_never_ends_keeps_tasks_waiting_for_a_minute_at_most() {
        let builds = RootfsBuilds::default();
        let began = Instant::now();
        assert!(!builds.looking_at(began), "nobody looks");
        let began_at = |builds: &RootfsBuilds, at| {
            builds
                .looks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(at);
        };
        began_at(&builds, began);
        assert!(builds.looking_at(began));
        assert!(builds.looking_at(began + Duration::from_secs(59)));
        assert!(!builds.looking_at(began + LOOK_BOUND));
        assert_eq!(LOOK_BOUND, Duration::from_mins(1));
        // A later look, after an environment was written, has a minute of its own.
        began_at(&builds, began + LOOK_BOUND);
        assert!(builds.looking_at(began + LOOK_BOUND));
        assert!(!builds.looking_at(began + LOOK_BOUND * 2));
    }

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
