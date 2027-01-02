//! Read-only views rebuilt from emitted events; execution caches never determine recovery.
use crate::EventContext;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use tqa_types::{Event, RunId, Seq, ServerFrame, ToolCallId, ToolStatus};

#[derive(Clone)]
pub(super) struct Call {
    pub id: ToolCallId,
    pub name: String,
    pub arguments: Value,
    pub context: EventContext,
    pub started: bool,
    pub ended: bool,
    pub result: Option<ToolStatus>,
}
pub(super) struct Attempt {
    pub context: EventContext,
    pub number: u32,
    pub complete: bool,
    pub calls: Vec<Call>,
}
pub(super) fn sequence(frame: &ServerFrame) -> Option<Seq> {
    match frame {
        ServerFrame::Event { seq, .. }
        | ServerFrame::PermissionRequest { seq, .. }
        | ServerFrame::Error { seq: Some(seq), .. } => Some(*seq),
        _ => None,
    }
}
/// Whether the history ends waiting for an approval that ADR-0035 removed: its last frame, sandbox states aside, is the
/// retired `run.parked` marker or an unanswered `permission.request`.
pub(super) fn ends_parked(frames: &[ServerFrame]) -> bool {
    frames
        .iter()
        .rev()
        .find(|frame| {
            !matches!(
                frame,
                ServerFrame::Event {
                    event: Event::SandboxState { .. },
                    ..
                }
            ) && sequence(frame).is_some()
        })
        .is_some_and(|frame| {
            matches!(
                frame,
                ServerFrame::PermissionRequest { .. }
                    | ServerFrame::Event {
                        event: Event::RunParked {},
                        ..
                    }
            )
        })
}
pub(super) fn attempts(frames: &[ServerFrame]) -> Vec<Attempt> {
    let mut attempts: Vec<Attempt> = Vec::new();
    // Where each step stands in the list. A long task has thousands of steps, and most events belong to the newest or to
    // none: searching the list for each event grew with the square of the task's length.
    let mut places: HashMap<(Option<&RunId>, Option<u32>), usize> = HashMap::new();
    // Steps where a decision engine acted: an attempt there is complete once its one call is journaled (ADR-0013).
    let mut acts: Vec<(Option<&RunId>, Option<u32>)> = Vec::new();
    for frame in frames {
        let ServerFrame::Event {
            event,
            run_id,
            step,
            ..
        } = frame
        else {
            continue;
        };
        let own = (run_id.as_ref(), *step);
        let index = places.get(&own).copied();
        if matches!(
            event,
            Event::Decision {
                point: tqa_types::DecisionPoint::BeforeStep,
                choice: tqa_types::DecisionChoice::Act { .. },
                ..
            }
        ) {
            acts.push(own);
        }
        if let Event::StepStarted { attempt, .. } = event {
            let next = Attempt {
                context: EventContext {
                    run_id: run_id.clone(),
                    step: *step,
                },
                number: *attempt,
                complete: false,
                calls: vec![],
            };
            if let Some(index) = index {
                attempts[index] = next;
            } else {
                places.insert(own, attempts.len());
                attempts.push(next);
            }
        } else if let Some(index) = index {
            apply(&mut attempts[index], event);
            if matches!(event, Event::ToolCall { .. }) && acts.contains(&own) {
                attempts[index].complete = true;
            }
        }
    }
    attempts
}
fn apply(attempt: &mut Attempt, event: &Event) {
    match event {
        Event::ToolCall {
            call_id,
            name,
            arguments,
        } => attempt.calls.push(Call {
            id: call_id.clone(),
            name: name.clone(),
            arguments: arguments.clone(),
            context: attempt.context.clone(),
            started: false,
            ended: false,
            result: None,
        }),
        Event::ModelCompleted { .. } => attempt.complete = true,
        Event::ToolStart { call_id }
        | Event::ToolEnd { call_id, .. }
        | Event::ToolResult { call_id, .. } => {
            if let Some(call) = attempt.calls.iter_mut().find(|call| &call.id == call_id) {
                match event {
                    Event::ToolStart { .. } => call.started = true,
                    Event::ToolEnd { .. } => call.ended = true,
                    Event::ToolResult { status, .. } => call.result = Some(*status),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}
/// The events that answer an open `call`, to be written in its own context: its end if it started, then its result.
pub(super) fn closing(call: &Call, status: ToolStatus, content: &str) -> Vec<Event> {
    let mut events = Vec::with_capacity(2);
    if call.started && !call.ended {
        events.push(Event::ToolEnd {
            call_id: call.id.clone(),
            status,
            exit_code: None,
            failure: None,
        });
    }
    events.push(Event::ToolResult {
        call_id: call.id.clone(),
        status,
        content: content.into(),
        target: None,
        evidence: None,
    });
    events
}
/// Failures of one call (its tool and canonical arguments) in a run (CORE-E-012, CORE-E-041).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Failures {
    /// Since the run's last successful call of a tool that changes the workspace (`changes_workspace`).
    pub recent: u32,
    /// In the whole run.
    pub total: u32,
}
/// Failures of one call with no change between that stop the run.
pub(super) const REPEATED_FAILURES: u32 = 3;
/// Failures of one call in a run that stop it whatever changed between (CORE-E-041).
pub(super) const RUN_FAILURES: u32 = 6;
/// The failure codes that count for neither limit (CORE-E-066): `save_screen` refused because the screen can't be covered
/// for sure now. It asks to be tried again, its arguments never differ, and what changes between, the screen, isn't the
/// workspace. It ends by itself: each try is one of the run's desktop actions, which are bounded.
const NOT_A_REPEAT: [&str; 1] = ["password_unsure"];
/// Why a run stops when one call has failed too often: three times with no change between, or six times in all.
/// `changes` says whether a tool's successful call may have changed the workspace.
pub(super) fn repeated(
    frames: &[ServerFrame],
    run: &RunId,
    changes: impl Fn(&str) -> bool,
) -> Option<&'static str> {
    let counts = failure_counts(frames, run, changes);
    if counts
        .values()
        .any(|failures| failures.recent >= REPEATED_FAILURES)
    {
        Some("the same tool call failed three times with no change between")
    } else if counts
        .values()
        .any(|failures| failures.total >= RUN_FAILURES)
    {
        Some("the same tool call failed six times in this run")
    } else {
        None
    }
}
pub(super) fn workspace_full_reported(frames: &[ServerFrame], run: &RunId) -> bool {
    frames.iter().any(|frame| {
        matches!(frame, ServerFrame::Event { run_id: Some(id), event: Event::WorkspaceFull { .. }, .. } if id == run)
    })
}
pub(super) fn failure_count(
    frames: &[ServerFrame],
    run: &RunId,
    call: &Call,
    changes: impl Fn(&str) -> bool,
) -> Failures {
    failure_counts(frames, run, changes)
        .get(&call_key(&call.name, &call.arguments))
        .copied()
        .unwrap_or_default()
}
fn call_key(name: &str, arguments: &Value) -> (String, String) {
    let mut canonical = arguments.clone();
    canonical.sort_all_objects();
    (name.into(), canonical.to_string())
}
/// One result counted: a failure adds to its call's counts; a successful change starts every recent count again.
fn counted(
    failures: &mut BTreeMap<(String, String), Failures>,
    key: &(String, String),
    status: ToolStatus,
    changes: impl Fn(&str) -> bool,
) {
    match status {
        ToolStatus::Error => {
            let count = failures.entry(key.clone()).or_default();
            count.recent += 1;
            count.total += 1;
        }
        ToolStatus::Ok if changes(&key.0) => {
            for count in failures.values_mut() {
                count.recent = 0;
            }
        }
        _ => {}
    }
}
/// Each call's failures in the run, in journal order: a successful call of a tool that changes the workspace starts
/// every call's recent count again; a failed one, or any other tool's, changes nothing.
fn failure_counts(
    frames: &[ServerFrame],
    run: &RunId,
    changes: impl Fn(&str) -> bool,
) -> BTreeMap<(String, String), Failures> {
    let mut calls = BTreeMap::new();
    let mut failures: BTreeMap<(String, String), Failures> = BTreeMap::new();
    for frame in frames {
        let ServerFrame::Event {
            run_id: Some(id),
            event,
            ..
        } = frame
        else {
            continue;
        };
        if id != run {
            continue;
        }
        match event {
            Event::StepStarted { .. } => calls.clear(),
            Event::ToolCall {
                call_id,
                name,
                arguments,
            } => {
                calls.insert(call_id.as_str(), call_key(name, arguments));
            }
            Event::ToolEnd {
                call_id,
                failure: Some(failure),
                ..
            } if NOT_A_REPEAT.contains(&failure.code()) => {
                calls.remove(call_id.as_str());
            }
            Event::ToolResult {
                call_id, status, ..
            } => {
                if let Some(key) = calls.get(call_id.as_str()) {
                    counted(&mut failures, key, *status, &changes);
                }
            }
            _ => {}
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::attempts;
    use serde_json::{Value, json};
    use std::time::{Duration, Instant};
    use tqa_types::ServerFrame;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// An event of `run`, in `step` or in none, as the journal has it.
    fn event(
        seq: usize,
        run: &str,
        step: Option<u32>,
        event: &Value,
    ) -> serde_json::Result<ServerFrame> {
        serde_json::from_value(json!({
            "type": "event", "seq": seq, "run_id": run, "step": step, "ts": "2026-12-26T08:00:00Z", "event": event,
        }))
    }

    // CORE-U-114: each event finds its own step, whatever stands between, and a step started again takes its old place.
    #[test]
    fn core_u_114_an_event_belongs_to_its_own_step() -> TestResult {
        let started = |attempt: u32| json!({"type": "step.started", "step": 1, "attempt": attempt});
        let called = |id: &str| json!({"type": "tool.call", "call_id": id, "name": "shell", "arguments": {}});
        let frames = [
            event(1, "r-1", Some(1), &started(1))?,
            event(2, "r-1", Some(1), &called("replaced"))?,
            event(3, "r-2", Some(1), &started(1))?,
            event(4, "r-1", Some(1), &started(2))?,
            event(5, "r-1", Some(1), &called("kept"))?,
            event(6, "r-2", Some(1), &called("other"))?,
            event(
                7,
                "r-1",
                None,
                &json!({"type": "text.delta", "text": "of no step"}),
            )?,
        ];
        let seen: Vec<_> = attempts(&frames)
            .into_iter()
            .map(|attempt| {
                let calls: Vec<_> = attempt
                    .calls
                    .iter()
                    .map(|call| call.id.to_string())
                    .collect();
                let run = attempt.context.run_id.map(|run| run.to_string());
                (run.unwrap_or_default(), attempt.number, calls.join(","))
            })
            .collect();
        let expected = [("r-1", 2, "kept"), ("r-2", 1, "other")];
        assert_eq!(
            seen,
            expected.map(|(run, number, calls)| (run.to_owned(), number, calls.to_owned()))
        );
        Ok(())
    }

    // CORE-U-114: a task that watches for days has thousands of short runs, and a wake lists their steps three times.
    // Searching the list for every event took a time that grew with the square of the task's length. The bound is far
    // above what one pass needs, also in a debug build on a busy computer.
    #[test]
    fn core_u_114_the_steps_of_seventy_thousand_events_are_listed_at_once() -> TestResult {
        let mut frames = Vec::with_capacity(70_000);
        for run in 0..10_000 {
            // As the gateway names them: the names of a day's runs begin alike.
            let name = format!("0195d8c0-0000-7000-8000-{run:012}");
            for (step, said) in [
                (None, json!({"type": "run.started", "run_id": name})),
                (None, json!({"type": "text.delta", "text": "of no step"})),
                (
                    Some(1),
                    json!({"type": "step.started", "step": 1, "attempt": 1}),
                ),
                (
                    Some(1),
                    json!({"type": "text.delta", "text": "Nothing new."}),
                ),
                (
                    Some(1),
                    json!({"type": "model.completed", "step": 1, "attempt": 1, "finish_reason": "stop"}),
                ),
                (
                    Some(1),
                    json!({"type": "step.completed", "step": 1, "duration_ms": 1}),
                ),
                (None, json!({"type": "text.delta", "text": "of no step"})),
            ] {
                frames.push(event(frames.len() + 1, &name, step, &said)?);
            }
        }
        let begun = Instant::now();
        let listed = attempts(&frames);
        let took = begun.elapsed();
        assert_eq!(listed.len(), 10_000);
        assert!(listed.iter().all(|attempt| attempt.complete));
        assert!(
            took < Duration::from_secs(1),
            "{} events took {took:?}",
            frames.len()
        );
        Ok(())
    }
}
