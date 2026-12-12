//! Tasks message each other (ADR-0042 section 9): `list_tasks` shows the person's own tasks with their ids, and
//! `send_to_task` sends one of them a message by id, which becomes its next turn. Both are answered by the gateway's
//! runtime routes, as the channel tools are; the tools never build a URL.
use super::channel::ChannelFailure;
use crate::Tool;
use async_trait::async_trait;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tqa_types::{TaskList, TaskMessage, TaskMessageSent};

/// The two tools' names, which a profile's tool allow-list may name.
pub const TASK_TOOL_NAMES: [&str; 2] = ["list_tasks", "send_to_task"];

/// The gateway's runtime task routes. Every call ends promptly when `cancel` fires; a failure keeps the gateway's code.
#[async_trait]
pub trait TaskClient: Send + Sync {
    /// The person's tasks, the most recently active first; `title` narrows them.
    async fn list(
        &self,
        title: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<TaskList, ChannelFailure>;
    /// Sends `message` to the task `task`; `key` makes a retry answer as the first call did.
    async fn send(
        &self,
        task: &str,
        message: &TaskMessage,
        key: &str,
        cancel: &CancellationToken,
    ) -> Result<TaskMessageSent, ChannelFailure>;
}

/// The two tools over one client.
pub fn tools(client: Arc<dyn TaskClient>) -> Vec<Arc<dyn Tool>> {
    let _ = client;
    Vec::new()
}

#[cfg(test)]
mod tests;
