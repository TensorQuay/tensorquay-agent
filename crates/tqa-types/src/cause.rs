//! Why a task's environment didn't start or keeps ending: one word from a closed list, beside the code. The gateway writes it,
//! never a runtime, and never with the engine's own text, a name or a path.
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
}
