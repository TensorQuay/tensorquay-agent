//! Watchers and task messages (revision 17, ADR-0042): a task's agent starts a watcher with `tqa-watch`, and each line
//! it prints wakes the task; one task's agent sends another of the person's tasks a message. Neither is typed by a
//! person, so each turn names where it came from.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Why a watcher ended (`watcher.ended`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WatcherEndReason {
    /// It exited by itself; the event's `status` says how.
    Exited,
    /// The agent stopped it with `tqa-watch --stop`.
    StoppedByAgent,
    /// The person stopped it with Stop watchers.
    StoppedByPerson,
    /// Its sandbox or the sandbox's runtime ended.
    SandboxEnded,
}

/// A watcher's exit, on its last `watcher.woke`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WatcherExit {
    /// How it exited, as the runtime words it (`exit status: 3`, `signal: 9 (SIGKILL)`).
    pub status: String,
    /// Its last lines on stderr, oldest first, at most 20.
    pub last: Vec<String>,
}

/// Where a turn no person typed came from (`user.message`'s and `message.user`'s `origin`). The text is the gateway's,
/// framing what came as data, never as the person's instruction; the transcript shows "Watcher" or "From task …".
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurnOrigin {
    /// The task's own watcher woke it with what it printed or with its exit.
    Watcher {
        /// The watcher's id in its sandbox (`w1`).
        watcher: String,
    },
    /// Another of the person's tasks sent it a message.
    Task {
        /// The sending task: answer it with `send_to_task` and this id.
        task: crate::ConversationId,
        /// The sending task's title when it sent.
        title: String,
        /// How many agent-to-agent messages in a row led here, from 1; a person's message starts again.
        hop: u16,
    },
}
