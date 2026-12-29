//! Durable append boundary; the runtime supplies sequencing, logging and delivery.
use async_trait::async_trait;
use tqa_types::{ErrorCode, Event, RunId, Seq};

/// The same run and step envelope used for durable events and local projection.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EventContext {
    /// The associated run, absent for a new user message.
    pub run_id: Option<RunId>,
    /// The associated step, absent before a step begins.
    pub step: Option<u32>,
}
/// A failed append; the core must stop writing immediately.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("event sink failed: {code}")]
pub struct SinkError {
    /// Stable failure classification without event contents.
    pub code: ErrorCode,
}
/// Assigns the sequence, writes the journal and delivers the event.
/// An append is never cancelled by the core; implementations bound their own write latency.
#[async_trait]
pub trait EventSink: Send + Sync {
    /// Appends exactly once and returns its durable sequence.
    ///
    /// # Errors
    /// Reports an unsuccessful append; callers must not attempt a compensating event.
    async fn emit(&self, event: Event, context: EventContext) -> Result<Seq, SinkError>;

    /// Whether the journal is nearly full, so that a run waits for [`EventSink::room`] before its next event. What ends a run
    /// doesn't wait: the room still left is for that.
    fn nearly_full(&self) -> bool {
        false
    }

    /// Ends when there is room again, or when waiting longer is no use; the core may drop it, since nothing is appended.
    async fn room(&self) {}

    /// What else belongs in the journal now, which a run writes itself after a tool's result, in its own sequence (a
    /// watcher that started or was stopped: RT-I-129). The same one until [`EventSink::noticed`] takes it, so one that a
    /// stopped run didn't write isn't lost.
    fn notice(&self) -> Option<Event> {
        None
    }

    /// `event`, the last answer of [`EventSink::notice`], stands in the journal.
    fn noticed(&self, _event: &Event) {}
}
