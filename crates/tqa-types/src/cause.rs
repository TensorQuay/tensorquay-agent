//! Why a task's environment didn't start or keeps ending, and why a run was ended from outside (revision 19): one word each,
//! from a closed list. The gateway writes them, never a runtime, and never with the engine's own text, a name or a path.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Why a task's environment didn't start (`cause` on `error`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StartCause {
    /// The engine ended it for its memory. A new task in the same workspace, or more memory, helps.
    Memory,
    /// The system ended it (a kill from outside), and the engine doesn't say why: most likely its memory. What helps for memory
    /// helps here.
    Killed,
    /// The task's history is over the runtime's limit, so no environment can go on with it; a new task in the same workspace
    /// can.
    History,
    /// The container engine or the microVM launcher refused.
    Engine,
    /// The host lacks something, or a setting it needs is missing.
    Host,
    /// The environment's image is gone or was replaced.
    Image,
    /// A size or a value of the environment isn't valid.
    Setting,
    /// The start took longer than it may.
    Slow,
    /// The environment failed before the agent ran.
    Environment,
    /// The sandbox got no address on its network.
    Network,
    /// The agent couldn't read its settings.
    AgentSettings,
    /// The gateway didn't take the agent in within its time.
    NoAnswer,
    /// The environment's image is older than what is asked of it.
    TooOld,
}

impl StartCause {
    /// Every word, for whoever reads one back.
    pub const ALL: [Self; 13] = [
        Self::Memory,
        Self::Killed,
        Self::History,
        Self::Engine,
        Self::Host,
        Self::Image,
        Self::Setting,
        Self::Slow,
        Self::Environment,
        Self::Network,
        Self::AgentSettings,
        Self::NoAnswer,
        Self::TooOld,
    ];

    /// The word on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::Killed => "killed",
            Self::History => "history",
            Self::Engine => "engine",
            Self::Host => "host",
            Self::Image => "image",
            Self::Setting => "setting",
            Self::Slow => "slow",
            Self::Environment => "environment",
            Self::Network => "network",
            Self::AgentSettings => "agent_settings",
            Self::NoAnswer => "no_answer",
            Self::TooOld => "too_old",
        }
    }

    /// The cause a stored word names; none for a word this version doesn't know.
    #[must_use]
    pub fn read(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cause| cause.as_str() == word)
    }
}

/// Why the gateway ended a run whose person may no longer run it (`cause` on `run.cancelled`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EndCause {
    /// Their account was switched off.
    AccountOff,
    /// They can no longer edit the workspace.
    WorkspaceAccess,
}

#[cfg(test)]
mod tests {
    use super::StartCause;

    // TEST: PROTO-U-059
    /// Every cause there is can be read back from the word it is stored as. The schema names them all, whatever the list does.
    #[test]
    fn proto_u_059_every_cause_is_read_back() -> Result<(), serde_json::Error> {
        let schema = serde_json::to_value(schemars::schema_for!(StartCause))?;
        let mut words = Vec::new();
        for variant in schema["oneOf"].as_array().into_iter().flatten() {
            words.extend(variant["const"].as_str().map(str::to_owned));
        }
        assert!(words.len() > 10, "control: {schema}");
        for word in words {
            let read = StartCause::read(&word).map(StartCause::as_str);
            assert_eq!(read, Some(word.as_str()));
        }
        Ok(())
    }
}
