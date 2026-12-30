//! A task in microVMs whose environment's file system the gateway is building waits in the line until the build ends
//! (GW-I-745): after an upgrade every one is built anew, and a start would only be refused meanwhile.
use super::SandboxManager;
use crate::GatewayError;
use sqlx::PgConnection;
use tqa_types::{ConversationId, QueuePosition, QueueReason, SandboxBackend};
use uuid::Uuid;

/// Waiting for a build: no place in line, since nobody is ahead.
pub(super) fn position() -> Option<QueuePosition> {
    QueuePosition::new(0)
        .ok()
        .map(|position| position.with_reason(QueueReason::EnvironmentBuild))
}

/// [`position`] for each of `tasks`.
pub(super) fn positions(tasks: &[Uuid]) -> impl Iterator<Item = (Uuid, QueuePosition)> + '_ {
    tasks.iter().filter_map(|id| Some((*id, position()?)))
}

impl SandboxManager {
    /// The caps a waiter must fit under now, with the images `building` ([`super::lease::Caps`]).
    pub(super) fn waiter_caps<'a>(&self, building: &'a [String]) -> super::lease::Caps<'a> {
        super::lease::Caps::of(
            &self.services.settings.current().limits,
            self.config.io_timeout(),
            building,
        )
    }

    /// Whether `image`'s microVM file system is on its way: its build runs or waits its turn, or the gateway is still
    /// looking which are missing and this one isn't there for the current VM host (GW-I-746).
    pub(crate) async fn rootfs_awaited(&self, image: &str) -> bool {
        let builds = &self.services.rootfs_builds;
        if builds.building(image) {
            return true;
        }
        if !builds.looking() {
            return false;
        }
        let current = self.rootfs_current(image).await.unwrap_or(false);
        // Asked again, since the look may have ended with this build begun or done meanwhile.
        !current && (builds.looking() || builds.building(image))
    }

    /// Whether `image` has a microVM file system that this VM host's image made, by its manifest alone; `None` when microVMs
    /// don't run here or it couldn't be read in time.
    pub(crate) async fn rootfs_current(&self, image: &str) -> Option<bool> {
        let backend = self.backend.firecracker()?;
        let pin: tqa_sandbox::ImageRef = image.parse().ok()?;
        tokio::time::timeout(self.config.io_timeout(), backend.template_current(&pin))
            .await
            .ok()?
            .ok()
    }

    /// Whether a microVM task's file system is on its way, for the image it is bound to or the one its next start may
    /// move it to. That is its environment's present one, unless the check refused it: no task moves to that
    /// (`registry::refresh`, GW-I-755). One refused only for want of this very build may still be offered at its end, and one not
    /// checked yet, as after an upgrade, will be. The three queries that ask for the present image say so alike: here, in the line
    /// (`admission::waiting`) and for a workspace's waiters ([`super::lease::admits_waiter`]). A run that is open without its
    /// sandbox waits for the present one too, though it goes on with its own.
    pub(super) async fn awaits_build(
        &self,
        backend: SandboxBackend,
        images: &[Option<String>],
    ) -> bool {
        if backend != SandboxBackend::Firecracker {
            return false;
        }
        for image in images.iter().flatten() {
            if self.rootfs_awaited(image).await {
                return true;
            }
        }
        false
    }

    /// [`Self::awaits_build`] for the start of `conversation`, wherever it is asked for.
    ///
    /// # Errors
    /// A store failure.
    pub(super) async fn start_awaits_build(
        &self,
        connection: &mut PgConnection,
        conversation: Uuid,
    ) -> Result<bool, GatewayError> {
        let row = sqlx::query!(
            "SELECT c.backend,c.template_digest,(SELECT t.image FROM templates t WHERE t.name=c.template AND t.enabled \
             AND (t.check_state<>'refused' OR t.check_reason LIKE 'rootfs_%')) AS \"current?\" FROM conversations c WHERE c.id=$1",
            conversation
        )
        .fetch_optional(connection)
        .await?;
        let Some(row) = row else { return Ok(false) };
        let Some(backend) = crate::workspaces::backend::parse(&row.backend) else {
            return Ok(false);
        };
        Ok(self
            .awaits_build(backend, &[Some(row.template_digest), row.current])
            .await)
    }

    /// As [`Self::start_awaits_build`], for a request that would start the task's sandbox (its files).
    ///
    /// # Errors
    /// A bounded store failure.
    pub(crate) async fn task_awaits_build(
        &self,
        id: &ConversationId,
    ) -> Result<bool, GatewayError> {
        let conversation = crate::conversations::uuid(id)?;
        self.bounded(async {
            let mut connection = self.services.pool.acquire().await?;
            self.start_awaits_build(&mut connection, conversation).await
        })
        .await
    }
}
