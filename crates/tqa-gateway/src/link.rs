//! Bounded runtime registration and typed runtime input handling.

mod endpoint;
mod history;
mod inbox;
mod mcp;
mod session;
pub(crate) use history::history;
pub(crate) use session::{Given, first_response_secs, given, record, snapshots_at, task_rules};
mod liveness;
mod protocol;
mod registry;
mod renewals;
mod socket;
mod workspace;
pub(crate) use endpoint::upgrade;
pub(crate) use protocol::{
    FrameSink, Received, StoreBounds, plain_journal, receive, receive_batch,
};
pub use registry::RuntimeHeartbeat;
pub(crate) use registry::{LinkRegistry, Registration, Told};
pub(crate) use workspace::{BLOB_BATCH_BYTES, BLOB_BATCH_HASHES};
/// For the link tests' fake journals, `stored` holding sequences 1, 2, ... in order: how many leading frames of `part`
/// are stored exactly as sent (`FrameSink::already_stored`'s real behaviour, GW-I-430).
#[cfg(test)]
fn leading_stored(stored: &[tqa_types::ServerFrame], part: &[tqa_types::ServerFrame]) -> usize {
    part.iter()
        .take_while(|frame| {
            crate::wire::sequence(frame)
                .and_then(|seq| seq.to_string().parse::<usize>().ok())
                .and_then(|seq| seq.checked_sub(1))
                .and_then(|index| stored.get(index))
                == Some(*frame)
        })
        .count()
}
#[cfg(test)]
mod batch_append_tests;
#[cfg(test)]
mod batch_tests;
#[cfg(test)]
mod outage_tests;
#[cfg(test)]
mod store_bounds_tests;
#[cfg(test)]
mod tests;
