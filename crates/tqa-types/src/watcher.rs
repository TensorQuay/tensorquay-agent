//! Watchers and task messages (revision 17, ADR-0042): a task's agent starts a watcher with `tqa-watch`, and each line
//! it prints wakes the task; one task's agent sends another of the person's tasks a message. Neither is typed by a
//! person, so each turn names where it came from.
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

use crate::{MAX_WATCHER_COMMAND_BYTES, MAX_WATCHERS};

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

/// A watcher that runs now (`watchers.now`, revision 19).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunningWatcher {
    /// Its id in its sandbox (`w1`).
    #[schemars(regex(pattern = "^w[0-9]{1,9}$"))]
    pub id: String,
    /// What it runs, as the agent gave it: plain text, at most 4,096 bytes.
    #[schemars(length(min = 1, max = 4096))]
    pub command: String,
    /// When it started, by the runtime's clock: RFC 3339.
    #[schemars(regex(
        pattern = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{1,9})?(Z|[+-][0-9]{2}:[0-9]{2})$"
    ))]
    pub started_at: String,
}

/// Reads the running watchers, within their bounds: they come from a sandbox and go to people's pages.
pub(crate) fn running<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<RunningWatcher>, D::Error> {
    let watchers = Vec::<RunningWatcher>::deserialize(deserializer)?;
    let bounded = watchers.len() <= MAX_WATCHERS
        && watchers.iter().enumerate().all(|(index, watcher)| {
            is_id(&watcher.id)
                && (1..=MAX_WATCHER_COMMAND_BYTES).contains(&watcher.command.len())
                && is_timestamp(&watcher.started_at)
                && watchers[..index].iter().all(|other| other.id != watcher.id)
        });
    if bounded {
        Ok(watchers)
    } else {
        Err(D::Error::custom(
            "watchers: expected at most 3, each with its own id (w1), a command of 1 through 4096 bytes and a time",
        ))
    }
}

fn is_id(id: &str) -> bool {
    id.strip_prefix('w').is_some_and(|number| {
        (1..=9).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Whether `text` has RFC 3339's form; whether that day exists is for whoever reads it as a time.
fn is_timestamp(text: &str) -> bool {
    let shaped = |text: &str, form: &str| {
        text.len() == form.len()
            && text.bytes().zip(form.bytes()).all(|(byte, wanted)| {
                if wanted == b'0' {
                    byte.is_ascii_digit()
                } else {
                    byte == wanted
                }
            })
    };
    let Some((seconds, rest)) = text.split_at_checked(19) else {
        return false;
    };
    let zone = match rest.strip_prefix('.') {
        Some(fraction) => {
            let zone = fraction.trim_start_matches(|digit: char| digit.is_ascii_digit());
            if !(1..=9).contains(&(fraction.len() - zone.len())) {
                return false;
            }
            zone
        }
        None => rest,
    };
    shaped(seconds, "0000-00-00T00:00:00")
        && (zone == "Z" || shaped(zone, "+00:00") || shaped(zone, "-00:00"))
}
