//! What `tqa-watch` and the runtime say to each other (ADR-0042): one JSON line each way over the abstract Unix socket
//! `@tqa-watch`, which has no file to remove and which only the sandbox's own processes reach (its network namespace,
//! or the microVM's kernel).
use serde::{Deserialize, Serialize};

/// The socket's abstract name.
pub const SOCKET: &str = "tqa-watch";
/// The most bytes of one request.
pub const MAX_REQUEST: usize = 16 * 1024;
/// The most bytes of a watcher's command.
pub const MAX_COMMAND: usize = tqa_types::MAX_WATCHER_COMMAND_BYTES;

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
pub fn request(name: &str, request: &Request) -> Result<Reply, ClientError> {
    use std::io::{BufRead as _, Read as _, Write as _};
    use std::os::linux::net::SocketAddrExt as _;
    let address = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())
        .map_err(|_| ClientError::Unreachable)?;
    let mut stream = std::os::unix::net::UnixStream::connect_addr(&address)
        .map_err(|_| ClientError::Unreachable)?;
    let bound = Some(std::time::Duration::from_secs(10));
    stream
        .set_read_timeout(bound)
        .and_then(|()| stream.set_write_timeout(bound))
        .map_err(|_| ClientError::Unreachable)?;
    let mut line = serde_json::to_vec(request).map_err(|_| ClientError::Garbled)?;
    line.push(b'\n');
    stream
        .write_all(&line)
        .map_err(|_| ClientError::Unreachable)?;
    let mut answer = String::new();
    std::io::BufReader::new(stream)
        .take(u64::try_from(MAX_REQUEST).unwrap_or(u64::MAX))
        .read_line(&mut answer)
        .map_err(|_| ClientError::Garbled)?;
    serde_json::from_str(&answer).map_err(|_| ClientError::Garbled)
}

/// `tqa-watch`'s usage, also its `--help`.
pub const USAGE: &str = "\
Usage: tqa-watch \"<command>\"  start a watcher: the runtime keeps it running after this call ends, and each line
                              it prints wakes this task with that line (at most one wake every 10 s). One argument
                              is shell text; several are a program and its arguments, each kept whole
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
pub fn parse_args(args: &[String]) -> Result<Action, String> {
    match args {
        [] => Ok(Action::Usage),
        [only] if only == "--help" || only == "-h" => Ok(Action::Usage),
        [only] if only == "--list" => Ok(Action::Ask(Request::List {})),
        [flag, id] if flag == "--stop" => Ok(Action::Ask(Request::Stop { id: id.clone() })),
        [first, ..] if first.starts_with('-') => Err(format!("{first} isn't understood here")),
        [only] => Ok(Action::Ask(Request::Start {
            command: only.clone(),
        })),
        command => Ok(Action::Ask(Request::Start {
            command: command
                .iter()
                .map(|arg| quoted(arg))
                .collect::<Vec<_>>()
                .join(" "),
        })),
    }
}

/// `arg` as one word of `sh`'s text: a plain word as it is, anything else in single quotes (RT-I-076).
fn quoted(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if plain {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// The runtime's answer to `asked`, for a person or an agent to read.
#[must_use]
pub fn render(asked: &Request, reply: &Reply) -> String {
    if !reply.ok {
        let why = reply.error.as_deref().unwrap_or("the runtime refused");
        return format!("tqa-watch: {why}");
    }
    match asked {
        Request::Start { .. } => {
            let id = reply.id.as_deref().unwrap_or("?");
            let log = reply.log.as_deref().unwrap_or("its log");
            format!(
                "Watcher {id} started: each line it prints wakes this task with that line. Its errors go to {log}. \
                 Stop it with: tqa-watch --stop {id}\n\
                 Each line must leave at once: many programs hold their output back when it isn't a terminal \
                 (grep --line-buffered, sed -u, jq --unbuffered, awk -W interactive, perl $|=1; else stdbuf -oL, \
                 or flush after each line). \
                 A saved key works only while you answer, so this watcher can't use one."
            )
        }
        Request::Stop { id } => format!("Watcher {id} stopped."),
        Request::List {} => {
            let listed = reply.watchers.as_deref().unwrap_or_default();
            if listed.is_empty() {
                return "No watcher runs.".to_owned();
            }
            listed
                .iter()
                .map(|watcher| {
                    format!(
                        "{}  {}  {}",
                        watcher.id,
                        age(watcher.age_seconds),
                        watcher.command
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
    }
}

/// A watcher's age in its largest unit.
fn age(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h", seconds / 3600),
    }
}

#[cfg(test)]
#[path = "watch_protocol_tests.rs"]
mod tests;
