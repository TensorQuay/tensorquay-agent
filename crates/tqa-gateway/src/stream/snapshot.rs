//! The client-facing sandbox snapshot a stream opens with, and re-sends after replay.
use crate::manager::start_failures::{self, Ended};
use crate::{GatewayError, app, conversations};
use tqa_sandbox::ReadinessSource;
use tqa_types::{
    ConversationId, ErrorCode, QueuePosition, SandboxBackend, SandboxState, SandboxSummary,
    ServerFrame, StartCause,
};

/// What a stream opened later is told of: the latest message failed, or the run that is still open lost its environment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Failed {
    Message(Ended),
    Run(Ended),
}

/// The current `session.ready`, and what failed, if something did.
///
/// # Errors
/// Fails on a bounded storage error.
pub(super) async fn ready(
    state: &app::State,
    id: &ConversationId,
    backend: SandboxBackend,
    resumed: bool,
) -> Result<(ServerFrame, Option<Failed>), GatewayError> {
    let (sandbox, queue, failed) = sandbox_state(state, id).await?;
    Ok((
        ServerFrame::SessionReady {
            conversation_id: id.clone(),
            resumed,
            sandbox: SandboxSummary::new(backend, sandbox),
            queue,
        },
        failed,
    ))
}

async fn sandbox_state(
    state: &app::State,
    conversation: &ConversationId,
) -> Result<(SandboxState, Option<QueuePosition>, Option<Failed>), GatewayError> {
    if state.links.is_ready(conversation).await {
        return Ok((
            state
                .events
                .run_activity(conversation)
                .await?
                .registered_state(),
            None,
            None,
        ));
    }
    let id = conversations::uuid(conversation)?;
    let phase = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT phase FROM sandbox_instances WHERE conversation_id=$1",
            id
        )
        .fetch_optional(&state.pool)
        .await?)
    })
    .await?;
    // A record being destroyed is not starting: the conversation is failing, waiting or going to sleep.
    if phase.as_deref().is_some_and(|phase| phase != "destroying") {
        return Ok((SandboxState::Creating, None, None));
    }
    if let Some(code) = latest_action_failure(state, id).await? {
        return Ok((SandboxState::Failed, None, Some(Failed::Message(code))));
    }
    // Accepted work without a sandbox record waits in the fair queue.
    if let Some(position) = state.manager.queue_position(conversation).await? {
        return Ok((SandboxState::Queued, Some(position), None));
    }
    if let Some(code) = open_run_failure(state, conversation, id).await? {
        return Ok((SandboxState::Failed, None, Some(Failed::Run(code))));
    }
    // Allocation is lazy: no record means the first message must still be allowed to start it.
    Ok((SandboxState::Destroyed, None, None))
}

/// A failure is derived, not stored as state: the conversation's latest accepted action failed, with this code.
/// A later action has a higher ordinal and clears it. One that waits for room (`actions::no_room`) is stored `failed` too, but
/// nothing failed: it neither tells of a failure nor clears one (GW-I-700).
async fn latest_action_failure(
    state: &app::State,
    id: uuid::Uuid,
) -> Result<Option<Ended>, GatewayError> {
    let latest = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query!(
            "SELECT execution_status,execution_error,execution_cause FROM idempotency WHERE conversation_id=$1 AND NOT (execution_status='failed' AND execution_error IS NULL AND held) ORDER BY ordinal DESC LIMIT 1",
            id
        )
        .fetch_optional(&state.pool)
        .await?)
    })
    .await?;
    Ok(latest.and_then(|row| {
        let code = stored(row.execution_error.as_deref());
        (row.execution_status == "failed").then(|| Ended {
            code,
            // What is stored with it, or else what the gateway still knows.
            cause: row
                .execution_cause
                .as_deref()
                .and_then(StartCause::read)
                .or_else(|| {
                    let kept = state.manager.start_failure(id);
                    start_failures::cause(code, kept.and_then(|kept| kept.cause))
                }),
        })
    }))
}

/// Why the last start for the task ended, while its run is still open: no message waits for it, and without this a page opened
/// later said nothing (GW-I-642).
async fn open_run_failure(
    state: &app::State,
    conversation: &ConversationId,
    id: uuid::Uuid,
) -> Result<Option<Ended>, GatewayError> {
    let Some(kept) = state.manager.start_failure(id) else {
        return Ok(None);
    };
    let open = state.events.run_activity(conversation).await?.unfinished();
    Ok(open.then_some(kept))
}

/// A stored failure's code.
fn stored(code: Option<&str>) -> ErrorCode {
    match code {
        Some("runtime_start_failed") => ErrorCode::RuntimeStartFailed,
        Some("decision_engine_unavailable") => ErrorCode::DecisionEngineUnavailable,
        Some(crate::actions::held::RUNTIME_TOO_OLD) => ErrorCode::UnsupportedProtocol,
        _ => ErrorCode::SandboxFailed,
    }
}

/// Tells a stream opened after the failure what happened and what helps.
pub(super) fn failed_action_notice(failed: Failed) -> ServerFrame {
    let (Ended { code, cause }, what, again) = match failed {
        Failed::Message(ended) => (
            ended,
            "The last message was not delivered",
            "Send it again to retry.",
        ),
        Failed::Run(ended) => (
            ended,
            "The run stopped with its environment",
            "Send a message to resume.",
        ),
    };
    let (why, next) = match (cause, code) {
        (Some(StartCause::Memory), _) => (
            "it ran out of memory",
            "Start a new task in the same workspace, or give this environment more memory.",
        ),
        (Some(StartCause::Killed), _) => (
            "the system ended it, most likely because it ran out of memory",
            "Start a new task in the same workspace, or give this environment more memory.",
        ),
        (Some(StartCause::History), _) => (
            "the task's history is too long for its environment",
            "Start a new task in the same workspace.",
        ),
        (_, ErrorCode::RuntimeStartFailed) => ("the runtime exited before it started", again),
        (_, ErrorCode::DecisionEngineUnavailable) => (
            "this task's decision engine is no longer available; an administrator must restore or re-enable it",
            again,
        ),
        (_, ErrorCode::UnsupportedProtocol) => (
            "this task's environment is too old to leave out what was chosen",
            "An administrator must rebuild it.",
        ),
        (_, _) => ("its sandbox failed", again),
    };
    ServerFrame::Error {
        seq: None,
        code,
        message: format!("{what}: {why}. {next}"),
        retryable: cause != Some(StartCause::History),
        target: None,
        cause,
    }
}
