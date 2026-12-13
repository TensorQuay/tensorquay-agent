//! Tasks message each other (ADR-0042 sections 9 to 11): what the runtime's `list_tasks` and `send_to_task` ask the
//! gateway (`GET /runtime/tasks`, `POST /runtime/tasks/{id}/messages`) and what it answers.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ConversationId;

/// At most this many tasks in one `list_tasks` answer, the most recently active first.
pub const MAX_LISTED_TASKS: usize = 50;
/// At most this many files go with one task message.
pub const MAX_TASK_ATTACHMENTS: usize = 32;
/// The agent-to-agent messages in a row a task message may end: one more is refused, until a person's message or a
/// watcher's wake starts the count again.
pub const MAX_TASK_HOPS: u16 = 3;

/// One of the person's own tasks.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskSummary {
    /// The task's id: the only address `send_to_task` takes.
    pub id: ConversationId,
    /// Its title, as the person sees it; titles change and repeat.
    pub title: String,
    /// Its environment template.
    pub environment: String,
    /// Whether a run is going.
    pub running: bool,
    /// When it was last active (RFC 3339).
    pub last_active_at: String,
    /// The task asking.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub this_task: bool,
}

/// `GET /runtime/tasks`'s answer.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskList {
    /// The person's tasks, the most recently active first.
    pub tasks: Vec<TaskSummary>,
}

/// `POST /runtime/tasks/{id}/messages`'s body.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskMessage {
    /// What to tell the other task.
    pub text: String,
    /// Workspace paths of the sender's files to go with it, as a person's attachments.
    #[serde(default)]
    pub attachments: Vec<String>,
}

/// A task named by id, with its title now.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskRef {
    /// Its id.
    pub id: ConversationId,
    /// Its title.
    pub title: String,
}

/// `POST /runtime/tasks/{id}/messages`'s answer: where the message went.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskMessageSent {
    /// The task it went to.
    pub task: TaskRef,
}
