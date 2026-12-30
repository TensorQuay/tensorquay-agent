//! Explicit process bounds, injectable for tests without adding environment configuration.
use crate::RuntimeError;
use std::time::Duration;

/// Bounded queue, history and I/O settings for one runtime process.
#[derive(Clone, Copy, Debug)]
pub struct RuntimeLimits {
    /// Entries in action, control and journal-command queues.
    pub queue_capacity: usize,
    /// Requested gateway history page length.
    pub history_page: usize,
    /// The same of a gateway that also ends a page by its size, and that size in bytes (revision 19).
    pub history_page_sized: usize,
    /// See [`Self::history_page_sized`].
    pub history_page_size: usize,
    /// Maximum encoded HTTP history page bytes.
    pub history_page_bytes: usize,
    /// Maximum encoded frames retained in the supervisor's history.
    pub history_bytes: usize,
    /// Maximum frames retained in the supervisor's history.
    pub history_frames: usize,
    /// From so many events on, the task's history file is made beside a run (CORE-E-051).
    pub filed_beside_from: u64,
    /// Bound for a link, configuration, history or WAL acknowledgement operation.
    pub io_timeout: Duration,
    /// Initial registration deadline, including token binding retries.
    pub start_timeout: Duration,
    /// Supervisor heartbeat cadence while a run is active.
    pub heartbeat_interval: Duration,
    /// Full-jitter reconnect base.
    pub reconnect_base: Duration,
    /// Full-jitter reconnect ceiling.
    pub reconnect_cap: Duration,
    /// Bound for owned shutdown cleanup, inside the container's stop timeout.
    pub shutdown_timeout: Duration,
    /// Bound for escaped-child cleanup.
    pub reap_timeout: Duration,
    /// Maximum child processes inspected per cleanup pass.
    pub max_children: usize,
    /// Bound for the workspace flush before a tool result is journaled (`sync_before_result`), outside the append's
    /// `io_timeout`: a result whose flush does not finish in time is not journaled.
    pub workspace_sync_timeout: Duration,
    /// The most one step of a run waits for this link to come back after a model attempt failed while it was down
    /// (CORE-U-062); the run's own wall clock bounds it too.
    pub link_wait: Duration,
    /// How long the registered link may receive nothing at all before the runtime asks with a ping of its own, which must
    /// be answered within `io_timeout` (RT-I-095). Twice the gateway's ping interval: its pings alone keep a good link
    /// from ever being asked.
    pub link_silence: Duration,
    /// How long a run waits for room in a log that is nearly full of events the gateway hasn't stored (RT-I-114).
    pub room_wait: Duration,
}

/// The default [`RuntimeLimits::workspace_sync_timeout`]. Well above `io_timeout`, because a flush after a large tool
/// output (an install, a build tree) writes that output back first; PERF-013 records the flush time after a large write
/// on the reference host, and this bound must stay above its p95.
pub const WORKSPACE_SYNC_TIMEOUT: Duration = Duration::from_mins(1);
impl RuntimeLimits {
    /// Approved queue/history/time defaults for the runtime image.
    pub const RECOMMENDED: Self = Self {
        queue_capacity: 64,
        history_page: 100,
        history_page_sized: 1000,
        history_page_size: 1024 * 1024,
        history_page_bytes: 32 * 1024 * 1024,
        history_bytes: 256 * 1024 * 1024,
        history_frames: 1_000_000,
        filed_beside_from: tqa_core::FILED_BESIDE_FROM,
        io_timeout: Duration::from_secs(5),
        start_timeout: Duration::from_mins(1),
        heartbeat_interval: Duration::from_secs(30),
        reconnect_base: Duration::from_millis(250),
        reconnect_cap: Duration::from_secs(5),
        shutdown_timeout: Duration::from_secs(8),
        reap_timeout: Duration::from_secs(1),
        max_children: 4096,
        link_wait: Duration::from_mins(2),
        link_silence: Duration::from_mins(1),
        room_wait: Duration::from_mins(1),
        workspace_sync_timeout: WORKSPACE_SYNC_TIMEOUT,
    };
    /// Rejects zero or internally inconsistent process bounds.
    ///
    /// # Errors
    /// Returns a configuration error before creating tasks or allocating queues.
    pub fn validate(self) -> Result<(), RuntimeError> {
        if [
            self.queue_capacity,
            self.history_page,
            self.history_page_sized,
            self.history_page_size,
            self.history_page_bytes,
            self.history_bytes,
            self.history_frames,
            self.max_children,
        ]
        .contains(&0)
            || [
                self.io_timeout,
                self.start_timeout,
                self.heartbeat_interval,
                self.reconnect_base,
                self.reconnect_cap,
                self.shutdown_timeout,
                self.reap_timeout,
                self.workspace_sync_timeout,
                self.link_wait,
                self.link_silence,
                self.room_wait,
            ]
            .iter()
            .any(Duration::is_zero)
            || self.reconnect_base > self.reconnect_cap
            || self.history_page > self.history_frames
            || self.history_page_bytes > self.history_bytes
        {
            return Err(RuntimeError::Configuration("runtime limits"));
        }
        Ok(())
    }
}
