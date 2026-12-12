//! What `tqa-watch` and the runtime say to each other (ADR-0042): one JSON line each way over the abstract Unix socket
//! `@tqa-watch`, which has no file to remove and which only the sandbox's own processes reach (its network namespace,
//! or the microVM's kernel).
use serde::{Deserialize, Serialize};

/// The socket's abstract name.
pub const SOCKET: &str = "tqa-watch";
/// The most bytes of one request.
pub const MAX_REQUEST: usize = 16 * 1024;
/// The most bytes of a watcher's command.
pub const MAX_COMMAND: usize = 4096;

/// What `tqa-watch` asks.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Start a watcher.
    Start {
        /// What it runs, with `sh -c`.
        command: String,
    },
    /// Stop a watcher.
    Stop {
        /// Its id (`w1`).
        id: String,
    },
    /// List the running watchers.
    List {},
}

/// A running watcher, as listed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    /// Its id (`w1`).
    pub id: String,
    /// What it runs.
    pub command: String,
    /// How long it has run.
    pub age_seconds: u64,
}

/// The runtime's answer.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    /// Whether it was done.
    pub ok: bool,
    /// A started watcher's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// A started watcher's stderr log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    /// The running watchers, for `list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watchers: Option<Vec<Listed>>,
    /// Why not, when `ok` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Why `tqa-watch` got no answer.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Nothing listens: not inside a task's sandbox, or the runtime is gone.
    #[error(
        "the runtime's watcher service isn't reachable; tqa-watch works only inside a task's sandbox"
    )]
    Unreachable,
    /// The answer wasn't one.
    #[error("the runtime's answer couldn't be read")]
    Garbled,
}

/// Asks the runtime listening on the abstract socket `name`, within 10 s.
///
/// # Errors
/// [`ClientError::Unreachable`] when nothing listens, [`ClientError::Garbled`] for a broken answer.
pub fn request(_name: &str, _request: &Request) -> Result<Reply, ClientError> {
    Err(ClientError::Unreachable)
}

/// `tqa-watch`'s usage, also its `--help`.
pub const USAGE: &str = "\
Usage: tqa-watch \"<command>\"  start a watcher: the runtime keeps it running after this call ends, and each line
                              it prints wakes this task with that line (at most one wake every 10 s)
       tqa-watch --list       list the running watchers
       tqa-watch --stop <id>  stop one
Print only what should wake you; a watcher's errors go to its log. At most 3 run at once, until the sandbox ends.";

/// What a command line asks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// A request for the runtime.
    Ask(Request),
    /// The usage.
    Usage,
}

/// Reads `tqa-watch`'s arguments (without the program's name).
///
/// # Errors
/// What is wrong with them.
pub fn parse_args(_args: &[String]) -> Result<Action, String> {
    Ok(Action::Usage)
}

/// The runtime's answer to `asked`, for a person or an agent to read.
#[must_use]
pub fn render(_asked: &Request, _reply: &Reply) -> String {
    String::new()
}

#[cfg(test)]
#[path = "watch_protocol_tests.rs"]
mod tests;
