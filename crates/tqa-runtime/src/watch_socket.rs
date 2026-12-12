//! The runtime's side of `tqa-watch` (ADR-0042): one request per connection, answered from the task's watchers.
use crate::watchers::Watchers;
use tokio::net::UnixListener;
use tokio_util::sync::CancellationToken;

/// Listens on the abstract socket `name`.
///
/// # Errors
/// When the name is taken or the socket can't be made.
pub(crate) fn bind(_name: &str) -> std::io::Result<UnixListener> {
    Err(std::io::Error::other("not built yet"))
}

/// Answers `tqa-watch` until `cancel`.
pub(crate) async fn serve(
    _listener: UnixListener,
    _watchers: Watchers,
    _cancel: CancellationToken,
) {
}

#[cfg(test)]
#[path = "watch_socket_tests.rs"]
mod tests;
