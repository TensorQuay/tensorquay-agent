//! A long task's journal, and what the cases on it wait for.
#![allow(dead_code, reason = "each file of tests takes what it needs")]
use crate::support::*;
use serde_json::{Value, json};
use tqa_context::plan_compaction_keeping;
use tqa_types::{
    COMPACTION_VERSION, CompactionSource, Event, FinishReason, RunId, Seq, ServerFrame, ToolStatus,
};

pub type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

pub fn add(frames: &mut Vec<ServerFrame>, run: Option<&RunId>, step: Option<u32>, event: Event) {
    frames.push(ServerFrame::Event {
        seq: Seq::from(frames.len() as u64 + 1),
        run_id: run.cloned(),
        step,
        ts: "2026-12-27T00:00:00Z".into(),
        event,
    });
}

/// `count` runs of twelve steps, each summed up before its ninth, by summaries that name no file.
pub fn journal(count: usize) -> Fallible<Vec<ServerFrame>> {
    let mut frames: Vec<ServerFrame> = Vec::new();
    for number in 1..=count {
        let run: RunId = format!("r-{}", frames.len() + 1).parse()?;
        let message = Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: format!("request {number}"),
            attachments: vec![],
        };
        add(&mut frames, None, None, message);
        let started = Event::RunStarted {
            run_id: run.clone(),
        };
        add(&mut frames, Some(&run), None, started);
        for step in 1..=12_u32 {
            if step == 9 {
                let plan = plan_compaction_keeping(&frames, 6)?.ok_or("nothing to fold")?;
                let summary = Event::Compaction {
                    through_seq: plan.through_seq,
                    source: CompactionSource::Fallback,
                    version: COMPACTION_VERSION,
                    first_message_filed: false,
                    summary: plan.fallback,
                };
                add(&mut frames, Some(&run), Some(step - 1), summary);
            }
            let call_id: tqa_types::ToolCallId = format!("{run}-{step}").parse()?;
            for event in [
                Event::StepStarted { step, attempt: 1 },
                Event::ToolCall {
                    call_id: call_id.clone(),
                    name: "read_file".into(),
                    arguments: json!({"path": format!("{number}/{step}.md")}),
                },
                Event::ModelCompleted {
                    step,
                    attempt: 1,
                    finish_reason: FinishReason::ToolCalls,
                },
                Event::ToolResult {
                    call_id,
                    status: ToolStatus::Ok,
                    content: format!("line {step} of {number}"),
                    target: None,
                    evidence: None,
                },
                Event::StepCompleted {
                    step,
                    duration_ms: 0,
                },
            ] {
                add(&mut frames, Some(&run), Some(step), event);
            }
        }
        let ended = Event::RunCompleted {
            run_id: run.clone(),
        };
        add(&mut frames, Some(&run), None, ended);
    }
    Ok(frames)
}

pub fn completed(f: &Fixture) -> usize {
    let frames = f.gateway.stored();
    let ends = frames.iter().filter(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::RunCompleted { .. },
                ..
            }
        )
    });
    ends.count()
}

/// The gateway announces `revision`; none, as one from before it said so.
pub fn announces(f: &Fixture, revision: Option<u16>) -> TestResult {
    let mut config = serde_json::to_value(session()?)?;
    if let Some(revision) = revision {
        config["gateway_revision"] = json!(revision);
    }
    let config = tqa_types::ClientFrame::parse(&serde_json::to_vec(&config)?)?;
    Ok(f.gateway.set_session(config)?)
}

/// How often the runtime asked for a page of the stored history.
pub fn pages_asked(f: &Fixture) -> usize {
    let requests = f.gateway.requests();
    let asked = requests
        .iter()
        .filter(|request| request.path == "/runtime/history");
    asked.count()
}

/// The part from the message of run `first` through the last event before that of run `behind`, or through the end.
pub fn part(frames: &[ServerFrame], first: usize, behind: Option<usize>) -> Fallible<Value> {
    let message = |number: usize| {
        let wanted = format!("request {number}");
        frames.iter().find_map(|frame| match frame {
            ServerFrame::Event {
                seq,
                event: Event::MessageUser { text, .. },
                ..
            } if *text == wanted => Some(*seq),
            _ => None,
        })
    };
    let through = match behind {
        Some(behind) => message(behind).and_then(Seq::previous),
        None => Some(Seq::from(frames.len() as u64)),
    };
    let from = message(first).ok_or("no such run")?;
    let through = through.ok_or("no such end")?;
    Ok(json!([{"from": from, "through": through}]))
}
