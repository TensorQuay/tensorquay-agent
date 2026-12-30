//! Journal-directed startup and step transitions; acknowledged work is never inferred from caches.
use super::{
    UserTurn, journal,
    session::{Execution, Stop, millis},
};
use crate::{CoreError, EventContext, RunOutcome};
use std::collections::BTreeSet;
use tqa_context::ResumePoint;
use tqa_types::{ErrorCode, Event, ServerFrame, ToolStatus};

impl Execution<'_> {
    pub(super) async fn execute(
        &mut self,
        point: ResumePoint,
        message: Option<UserTurn>,
    ) -> Result<RunOutcome, Stop> {
        if self.shutdown.is_cancelled() {
            return Err(Stop::Shutdown);
        }
        // A run parked for an approval before ADR-0035 has nothing to wait for; its waiting call never runs.
        if let ResumePoint::NextStep { run_id, .. }
        | ResumePoint::ToolPhase { run_id, .. }
        | ResumePoint::RetryModel { run_id, .. } = &point
            && super::journal::ends_parked(&self.frames)
        {
            self.context.run_id = Some(run_id.clone());
            return Err(Stop::Failed(
                tqa_types::ErrorCode::ApprovalsRemoved,
                "approvals were removed; send a message to continue".into(),
            ));
        }
        let (step, attempt, tools) = match point {
            ResumePoint::Idle { .. } => {
                self.close_dangling().await?;
                let Some(message) = message else {
                    return Ok(RunOutcome::Idle);
                };
                self.context = EventContext::default();
                if let Some(choice) = super::brief::choice_event(&self.frames, &message) {
                    self.append(choice).await?;
                }
                let seq = self.append(super::brief::message_event(message)?).await?;
                let run_id = super::run_id_for_message(seq)?;
                self.context.run_id = Some(run_id);
                self.append(Event::RunStarted {
                    run_id: self.run_id()?,
                })
                .await?;
                self.context_loaded().await?;
                (1, 1, false)
            }
            ResumePoint::StartRun { run_id } => {
                self.context.run_id = Some(run_id.clone());
                self.append(Event::RunStarted { run_id }).await?;
                self.context_loaded().await?;
                (1, 1, false)
            }
            ResumePoint::NextStep { run_id, step } => {
                self.context.run_id = Some(run_id);
                self.resumed(step).await?;
                if self.previous_was_final() {
                    return self.complete_run().await;
                }
                self.guard()?;
                self.warnings().await?;
                self.step_budget()?;
                self.check_progress().await?;
                (step, 1, false)
            }
            ResumePoint::RetryModel {
                run_id,
                step,
                attempt,
            } => {
                self.context = EventContext {
                    run_id: Some(run_id),
                    step: Some(step),
                };
                self.resumed(step).await?;
                (step, attempt, false)
            }
            ResumePoint::ToolPhase { run_id, step, .. } => {
                self.context = EventContext {
                    run_id: Some(run_id),
                    step: Some(step),
                };
                self.resumed(step).await?;
                self.recover_tools().await?;
                (step, self.current_attempt()?.number, true)
            }
        };
        self.follow_choice().await?;
        self.catch_up_history().await?;
        self.advance_steps(step, attempt, tools).await
    }
    async fn advance_steps(
        &mut self,
        mut step: u32,
        mut attempt: u32,
        mut tool_phase: bool,
    ) -> Result<RunOutcome, Stop> {
        loop {
            self.guard()?;
            self.context.step = Some(step);
            self.step_started = Some(self.runner.clock.now());
            self.repeated_failure()?;
            // A resumed tool phase keeps the engine's journaled selection (ADR-0013 point 4).
            let selected = if tool_phase {
                match self.journaled_selection() {
                    Some(selected) => selected,
                    None => self
                        .current_attempt()?
                        .calls
                        .iter()
                        .map(|call| call.id.to_string())
                        .collect::<BTreeSet<_>>(),
                }
            } else {
                Box::pin(self.model_phase(step, attempt)).await?
            };
            let has_calls = !self.current_attempt()?.calls.is_empty();
            self.tool_phase(&selected).await?;
            self.finish_step(step).await?;
            if !has_calls {
                return self.complete_run().await;
            }
            self.check_progress().await?;
            self.warnings().await?;
            self.step_budget()?;
            self.guard()?;
            step = step
                .checked_add(1)
                .ok_or(CoreError::Internal("step counter exhausted"))?;
            attempt = 1;
            tool_phase = false;
        }
    }
    /// The run goes on in this process, unless this one began it just now, before it prepared it.
    async fn resumed(&mut self, from_step: u32) -> Result<(), Stop> {
        if self.runner.begun && from_step == 1 {
            return self.context_loaded().await;
        }
        self.append(Event::RunResumed {
            run_id: self.run_id()?,
            from_step,
        })
        .await?;
        self.context_loaded().await
    }
    /// Reports what this process loaded into the instruction slot, once per start or resume of a run.
    async fn context_loaded(&mut self) -> Result<(), Stop> {
        if let Some(loaded) = &self.runner.prompt.loaded {
            self.append(loaded.clone().into_event()).await?;
        }
        Ok(())
    }
    async fn finish_step(&mut self, step: u32) -> Result<(), Stop> {
        self.emit(Event::StepCompleted {
            step,
            duration_ms: millis(self.active_step_time()),
        })
        .await?;
        self.step_started = None;
        Ok(())
    }
    async fn complete_run(&mut self) -> Result<RunOutcome, Stop> {
        if self.shutdown.is_cancelled() {
            return Err(Stop::Shutdown);
        }
        if self.cancel.is_cancelled() {
            return Err(Stop::Cancel);
        }
        self.append(Event::RunCompleted {
            run_id: self.run_id()?,
        })
        .await?;
        Ok(RunOutcome::Completed)
    }
    fn step_budget(&self) -> Result<(), Stop> {
        let completed = self
            .frames
            .iter()
            .filter(|frame| {
                matches!(frame, tqa_types::ServerFrame::Event {
            run_id, event: Event::StepCompleted { .. }, .. } if *run_id == self.context.run_id)
            })
            .count();
        if completed >= self.runner.limits.max_steps as usize {
            return Err(Stop::Failed(
                ErrorCode::Budget,
                "the run's step budget was reached".into(),
            ));
        }
        Ok(())
    }
    fn previous_was_final(&self) -> bool {
        journal::attempts(&self.frames)
            .iter()
            .rev()
            .find(|attempt| attempt.context.run_id == self.context.run_id)
            .is_some_and(|attempt| attempt.complete && attempt.calls.is_empty())
    }
    async fn close_dangling(&mut self) -> Result<(), Stop> {
        for (context, event) in close_open_calls(&self.frames) {
            self.context = context;
            self.append(event).await?;
        }
        Ok(())
    }
    async fn recover_tools(&mut self) -> Result<(), Stop> {
        for call in self.current_attempt()?.calls {
            if call.started && call.result.is_none() {
                self.guard()?;
                self.close_call(&call, ToolStatus::Interrupted, &interrupted(&call))
                    .await?;
            }
        }
        Ok(())
    }
}
/// The events that answer, as interrupted, every call the ended runs in `frames` left open (a sandbox that was cut, or a
/// run that the gateway ended), each with the context it belongs in. No later turn is valid before them.
pub(super) fn close_open_calls(frames: &[ServerFrame]) -> Vec<(EventContext, Event)> {
    journal::attempts(frames)
        .into_iter()
        .filter(|attempt| attempt.complete)
        .flat_map(|attempt| attempt.calls)
        .filter(|call| call.result.is_none())
        .flat_map(|call| {
            journal::closing(&call, ToolStatus::Interrupted, &interrupted(&call))
                .into_iter()
                .map(move |event| (call.context.clone(), event))
        })
        .collect()
}
fn interrupted(call: &journal::Call) -> String {
    if call.started && call.name == "git_push" {
        tqa_tools::ToolError::from(tqa_types::GitPushFailure::OutcomeUnknown).model_message()
    } else if call.started
        && let Some(words) = tqa_tools::in_doubt(&call.name)
    {
        format!("the sandbox stopped while this tool ran. {words}")
    } else if call.started && call.name == "shell" {
        // It can have done anything, and half of it.
        "the sandbox stopped while this command ran; it may have run in part: check before you run it again".into()
    } else {
        "the sandbox stopped while this tool ran; it may be retried".into()
    }
}
