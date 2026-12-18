//! Tasks message each other (ADR-0042 section 9): `list_tasks` shows the person's own tasks with their ids, and
//! `send_to_task` sends one of them a message by id, which becomes its next turn. Both are answered by the gateway's
//! runtime routes, as the channel tools are; the tools never build a URL.
use super::{absent, arguments, channel::ChannelFailure, specification};
use crate::{PreparedAction, Tool, ToolContext, ToolError, ToolOutput, ToolSpec};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fmt::Write as _, future::Future, sync::Arc};
use tokio_util::sync::CancellationToken;
use tqa_types::{
    ConversationId, MAX_TASK_ATTACHMENTS, MAX_TASK_HOPS, TaskList, TaskMessage, TaskMessageSent,
    TaskSummary,
};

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
    vec![
        Arc::new(ListTasks::new(client.clone())),
        Arc::new(SendToTask::new(client)),
    ]
}

/// Runs `call`, ending with `Cancelled` as soon as the call is cancelled, a refusal said in words.
async fn cancellable<T>(
    cx: &ToolContext,
    call: impl Future<Output = Result<T, ChannelFailure>>,
) -> Result<T, ToolError> {
    tokio::select! {
        biased;
        () = cx.cancel.cancelled() => Err(ToolError::Cancelled),
        result = call => result.map_err(|failure| ToolError::channel(&failure.code, &words(&failure))),
    }
}

/// What a refusal means for the model, by the gateway's code; any other keeps the gateway's own sentence. A
/// `not_found` naming a file in `details.path` is that attachment missing from the workspace (GW-I-422), not the task
/// (TOOL-U-169). The hourly limit says when sending works again, from the refusal's `Retry-After` (TOOL-U-170).
fn words(failure: &ChannelFailure) -> String {
    let file = failure
        .details
        .as_ref()
        .and_then(|details| details["path"].as_str());
    match (failure.code.as_str(), file) {
        ("not_found", Some(path)) => format!(
            "{path}: there is no such file in your workspace, so nothing was sent; check the path and send again"
        ),
        ("not_found", None) => "no such task of yours: list_tasks shows your tasks' ids".to_owned(),
        ("own_task", _) => "this is your own task; send to another one".to_owned(),
        ("hop_limit", _) => format!(
            "not sent: tasks may send each other at most {MAX_TASK_HOPS} messages in a row without the person, and this \
             would be one more. If it answered that task's question, that task is told that no answer comes. Don't send \
             it again; say in your answer what you would have sent. A person's message or a watcher's line starts the \
             count again"
        ),
        ("task_messages_limit", _) => format!(
            "this task (yours, not the one you wrote to) has sent its messages to other tasks for this hour, so nothing \
             was sent; {}. If it answered that task's question, that task is told that no answer comes",
            failure
                .retry_after_seconds
                .map_or_else(|| "try again later".to_owned(), in_minutes)
        ),
        _ => failure.message.clone(),
    }
}

/// "try again in about N minutes", rounded up to a whole minute and never less than one.
fn in_minutes(seconds: u64) -> String {
    match seconds.div_ceil(60).max(1) {
        1 => "try again in about 1 minute".to_owned(),
        minutes => format!("try again in about {minutes} minutes"),
    }
}

/// `list_tasks`.
struct ListTasks {
    spec: ToolSpec,
    client: Arc<dyn TaskClient>,
}

impl ListTasks {
    fn new(client: Arc<dyn TaskClient>) -> Self {
        let parameters = json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["title"],
            "properties": {
                "title": {"type": ["string", "null"], "description": "Only tasks whose title contains this, case ignored; null for all."}
            }
        });
        Self {
            spec: specification(
                "list_tasks",
                "List the person's own tasks, the most recently active first (at most 50): each one's id, title, \
                 environment, whether a run is going and when it was last active; this task is marked. Use a task's id \
                 with send_to_task.",
                parameters,
                true,
            ),
            client,
        }
    }
}

/// One task's line.
fn line(task: &TaskSummary) -> String {
    let state = if task.running { "running" } else { "idle" };
    let mut line = format!(
        "- {}: {:?} ({}), {state}, last active {}",
        task.id, task.title, task.environment, task.last_active_at
    );
    if task.this_task {
        line.push_str(" (this task)");
    }
    line
}

#[async_trait]
impl Tool for ListTasks {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn null_means_absent(&self) -> bool {
        true
    }
    async fn call(&self, args: Value, cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            title: Option<String>,
        }
        let args: Args = arguments(args)?;
        let title = absent(args.title);
        let listed = cancellable(cx, self.client.list(title.as_deref(), &cx.cancel)).await?;
        if listed.tasks.is_empty() {
            return Ok(ToolOutput::text(match title {
                Some(title) => format!("No task of the person's has a title containing {title:?}."),
                None => "No task of the person's was found.".to_owned(),
            }));
        }
        let mut text = format!(
            "The person's tasks, the most recently active first ({}):",
            listed.tasks.len()
        );
        for task in &listed.tasks {
            let _ = write!(text, "\n{}", line(task));
        }
        text.push_str("\nSend one a message with send_to_task and its id.");
        Ok(ToolOutput::text(text))
    }
}

/// `send_to_task`.
struct SendToTask {
    spec: ToolSpec,
    client: Arc<dyn TaskClient>,
}

impl SendToTask {
    fn new(client: Arc<dyn TaskClient>) -> Self {
        let parameters = json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["task_id", "text", "attachments"],
            "properties": {
                "task_id": {"type": "string", "description": "The task's id, from list_tasks or from the person."},
                "text": {"type": "string", "minLength": 1, "description": "What to tell it."},
                "attachments": {
                    "type": ["array", "null"],
                    "items": {"type": "string"},
                    "maxItems": MAX_TASK_ATTACHMENTS,
                    "description": "Workspace paths of files to go with it, or null. That task finds them under uploads/, as a person's uploads."
                }
            }
        });
        Self {
            spec: specification(
                "send_to_task",
                "Send a message to another of the person's tasks, by its id, never its title (titles change and \
                 repeat): confirm the right task once, then use its id every time. It becomes that task's next turn, \
                 as a person's message would, marked as from this task, so its agent can answer back with \
                 send_to_task; files go with it as a person's uploads, into its uploads/ folder.",
                parameters,
                false,
            ),
            client,
        }
    }

    async fn run(&self, args: Value, key: &str, cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            task_id: String,
            text: String,
            #[serde(default)]
            attachments: Vec<String>,
        }
        let args: Args = arguments(args)?;
        let task: ConversationId = args.task_id.trim().parse().map_err(|_| {
            ToolError::invalid(
                "task_id",
                "expected a task's id from list_tasks, never its title",
            )
        })?;
        if args.text.trim().is_empty() {
            return Err(ToolError::invalid("text", "the message is empty"));
        }
        if args.attachments.len() > MAX_TASK_ATTACHMENTS {
            return Err(ToolError::invalid(
                "attachments",
                "at most 32 files go with one message",
            ));
        }
        let attachments = args
            .attachments
            .iter()
            .map(|path| relative(cx, path))
            .collect::<Result<Vec<_>, _>>()?;
        let message = TaskMessage {
            text: args.text,
            attachments,
        };
        let sent = cancellable(
            cx,
            self.client.send(task.as_str(), &message, key, &cx.cancel),
        )
        .await?;
        Ok(ToolOutput::text(format!(
            "Sent to task {:?} ({}). Its answer, if it sends one, comes later as a message from that task: end your \
             turn to wait for it, and don't guess what it will say.",
            sent.task.title, sent.task.id
        )))
    }
}

/// A file's path as the other file tools take it, absolute in the workspace or relative to it, as the workspace-relative
/// path the gateway reads (TOOL-U-168); one outside the workspace is refused, naming it.
fn relative(cx: &ToolContext, path: &str) -> Result<String, ToolError> {
    let outside = || {
        ToolError::invalid(
            "attachments",
            &format!("{path}: give a file inside the workspace, such as uploads/photo.png"),
        )
    };
    let resolved = cx.workspace.resolve(path).map_err(|_| outside())?;
    let inside = resolved
        .strip_prefix(cx.workspace.path())
        .map_err(|_| outside())?;
    let relative = inside.to_str().ok_or_else(outside)?;
    if relative.is_empty() {
        return Err(outside());
    }
    Ok(relative.to_owned())
}

#[async_trait]
impl Tool for SendToTask {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn null_means_absent(&self) -> bool {
        true
    }
    async fn call(&self, args: Value, cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.run(args, "", cx).await
    }
    async fn call_prepared(
        &self,
        action: PreparedAction,
        cx: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        let context = action.context();
        let key = super::channel::idempotency_key(
            &context.run_id.to_string(),
            &context.call_id.to_string(),
        );
        let (_, args) = action.into_call();
        self.run(args, &key, cx).await
    }
}

#[cfg(test)]
mod tests;
