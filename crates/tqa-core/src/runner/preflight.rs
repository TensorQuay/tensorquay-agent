//! Initialization failures use the same durable turn/run boundary without model services.
use super::{UserTurn, journal, recovery, run_id_for_message, validate_turn};
use crate::{
    CoreError, EventContext, EventSink, RunOutcome, SinkError, limits::LOCAL_PROJECTION_TIMESTAMP,
};
use tokio_util::sync::CancellationToken;
use tqa_context::ResumePoint;
use tqa_types::{ErrorCode, Event, RunId, Seq, ServerFrame};

/// A classified initialization failure and the pending turn it prevents from executing.
pub struct PreRunFailure<'a> {
    /// Complete contiguous journal, including initialization status events.
    pub history: &'a [ServerFrame],
    /// A new turn, or no turn when resuming the journal after shutdown.
    pub message: Option<UserTurn>,
    /// Stable initialization failure code.
    pub code: ErrorCode,
    /// Fixed reason within 256 UTF-8 bytes without controls; never process output or credentials.
    pub reason: &'a str,
}

/// Journals a pending turn and its failed run without constructing or calling model services, first answering the calls
/// that an ended run left open, as a start that succeeds does (CORE-U-099): otherwise the turn would be refused as busy,
/// and nobody told why.
/// Shutdown leaves the append boundary resumable; an in-progress append is always awaited.
///
/// # Errors
/// Rejects invalid input/history or an already started model step; sink failure stops all writes.
pub async fn fail_before_run(
    sink: &dyn EventSink,
    input: PreRunFailure<'_>,
    shutdown: &CancellationToken,
) -> Result<RunOutcome, CoreError> {
    if input.reason.is_empty()
        || input.reason.len() > 256
        || input.reason.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidConfiguration("pre-run failure reason"));
    }
    let failed = Event::RunFailed {
        // The run's own name is set once it is known.
        run_id: run_id_for_message(Seq::from(1))?,
        code: input.code,
        reason: input.reason.into(),
        provider_message: None,
        provider_code: None,
        too_long: None,
        failure: Some(tqa_types::RunFailure::of(input.code)),
    };
    let ended = end_before_run(sink, (input.history, input.message), shutdown, failed).await?;
    Ok(ended.unwrap_or(RunOutcome::Failed {
        code: input.code,
        reason: input.reason.into(),
    }))
}

/// Journals the stop of a run that has begun ([`begin_run`]) and asked nothing yet.
///
/// # Errors
/// As [`fail_before_run`].
pub async fn cancel_before_run(
    sink: &dyn EventSink,
    history: &[ServerFrame],
    shutdown: &CancellationToken,
) -> Result<RunOutcome, CoreError> {
    let cancelled = Event::RunCancelled {
        run_id: run_id_for_message(Seq::from(1))?,
        cause: None,
    };
    let ended = end_before_run(sink, (history, None), shutdown, cancelled).await?;
    Ok(ended.unwrap_or(RunOutcome::Cancelled))
}

/// Journals a pending turn and its run's start, for a preparation that takes time: the page shows the message, and a Stop has a
/// run to name. The events it wrote, with the times of [`LOCAL_PROJECTION_TIMESTAMP`]; `None` when a shutdown came between, and
/// the journal is resumable. The run then goes on with [`crate::RunnerDeps::begun`].
///
/// # Errors
/// As [`fail_before_run`].
pub async fn begin_run(
    sink: &dyn EventSink,
    history: &[ServerFrame],
    message: UserTurn,
    shutdown: &CancellationToken,
) -> Result<Option<Vec<ServerFrame>>, CoreError> {
    let mut writer = FailureJournal::new(sink, history, shutdown);
    let begun = writer.begin(history, Some(message)).await?;
    Ok(begun.map(|_| writer.written))
}

/// Ends the run of `message`, or the one that has begun, with `end`, whose run is named here; an outcome when it came to nothing.
async fn end_before_run(
    sink: &dyn EventSink,
    (history, message): (&[ServerFrame], Option<UserTurn>),
    shutdown: &CancellationToken,
    mut end: Event,
) -> Result<Option<RunOutcome>, CoreError> {
    let mut writer = FailureJournal::new(sink, history, shutdown);
    let Some(run) = writer.begin(history, message).await? else {
        return Ok(Some(if shutdown.is_cancelled() {
            RunOutcome::Interrupted
        } else {
            RunOutcome::Idle
        }));
    };
    if let Event::RunFailed { run_id, .. } | Event::RunCancelled { run_id, .. } = &mut end {
        *run_id = run;
    }
    let written = writer.append(end).await?;
    Ok(written.is_none().then_some(RunOutcome::Interrupted))
}

struct FailureJournal<'a> {
    sink: &'a dyn EventSink,
    shutdown: &'a CancellationToken,
    context: EventContext,
    previous: Option<Seq>,
    written: Vec<ServerFrame>,
}
impl<'a> FailureJournal<'a> {
    fn new(
        sink: &'a dyn EventSink,
        history: &[ServerFrame],
        shutdown: &'a CancellationToken,
    ) -> Self {
        Self {
            sink,
            shutdown,
            context: EventContext::default(),
            previous: history.iter().rev().find_map(journal::sequence),
            written: Vec::new(),
        }
    }
    /// The run of `message`, begun, or the one that has begun already; `None` when there is none, or a shutdown came between.
    async fn begin(
        &mut self,
        history: &[ServerFrame],
        message: Option<UserTurn>,
    ) -> Result<Option<RunId>, CoreError> {
        let point = tqa_context::resume_point(history)?;
        if message.is_some() && !matches!(point, ResumePoint::Idle { .. }) {
            return Err(CoreError::Busy);
        }
        if let Some(message) = &message {
            validate_turn(message)?;
        }
        if self.shutdown.is_cancelled() {
            return Ok(None);
        }
        let Some((run_id, started)) = self.start(point, history, message).await? else {
            return Ok(None);
        };
        self.context.run_id = Some(run_id.clone());
        if !started {
            let run_id = run_id.clone();
            if self.append(Event::RunStarted { run_id }).await?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(run_id))
    }
    async fn start(
        &mut self,
        point: ResumePoint,
        history: &[ServerFrame],
        message: Option<UserTurn>,
    ) -> Result<Option<(RunId, bool)>, CoreError> {
        match point {
            ResumePoint::Idle { .. } => {
                if !self.close_open_calls(history).await? {
                    return Ok(None);
                }
                let Some(message) = message else {
                    return Ok(None);
                };
                if let Some(choice) = super::brief::choice_event(history, &message)
                    && self.append(choice).await?.is_none()
                {
                    return Ok(None);
                }
                let Some(seq) = self.append(super::brief::message_event(message)?).await? else {
                    return Ok(None);
                };
                Ok(Some((run_id_for_message(seq)?, false)))
            }
            ResumePoint::StartRun { run_id } => Ok(Some((run_id, false))),
            ResumePoint::NextStep { run_id, step: 1 } => Ok(Some((run_id, true))),
            _ => Err(CoreError::Busy),
        }
    }
    /// Answers the calls that ended runs left open; `false` when a shutdown came in between, for the next start to go on.
    async fn close_open_calls(&mut self, history: &[ServerFrame]) -> Result<bool, CoreError> {
        for (context, event) in recovery::close_open_calls(history) {
            self.context = context;
            if self.append(event).await?.is_none() {
                return Ok(false);
            }
        }
        self.context = EventContext::default();
        Ok(true)
    }
    async fn append(&mut self, event: Event) -> Result<Option<Seq>, CoreError> {
        if self.shutdown.is_cancelled() {
            return Ok(None);
        }
        let seq = self.sink.emit(event.clone(), self.context.clone()).await?;
        if seq == Seq::ZERO
            || self
                .previous
                .is_some_and(|previous| previous.next() != Some(seq))
        {
            return Err(CoreError::Sink(SinkError {
                code: ErrorCode::SeqGap,
            }));
        }
        self.previous = Some(seq);
        self.written.push(ServerFrame::Event {
            seq,
            run_id: self.context.run_id.clone(),
            step: self.context.step,
            ts: LOCAL_PROJECTION_TIMESTAMP.into(),
            event,
        });
        Ok(Some(seq))
    }
}
