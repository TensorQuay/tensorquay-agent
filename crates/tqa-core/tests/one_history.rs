//! F230 (measured on 26 Dec 2026: three copies of a task's history, and a fourth for moments, ended its environment at a third
//! of the history it could have had). CORE-U-110: a run owns the history it is given and gives it back as it was.
//! CORE-U-112: the reasoning states that a summary replaced leave the memory, the others stay and are replayed as before.
mod support;
use serde_json::json;
use std::error::Error;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{CoreError, RunOutcome, Runner};
use tqa_llm::{CompletionRequest, ContentPart, FinishReason, StreamChunk};
use tqa_testkit::ProviderReply;
use tqa_tools::ToolRegistry;
use tqa_types::{
    COMPACTION_VERSION, CompactionSource, CompactionSummary, Event, FinishReason as WireFinish,
    ReasoningItem, Seq, ServerFrame, ToolStatus, WireProtocol,
};

type Fallible<T> = Result<T, Box<dyn Error>>;

fn person(text: &str) -> Event {
    Event::MessageUser {
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    }
}

/// `steps` steps of the run in progress, each with a state of its own and a result of about four kilobytes.
fn steps(events: &mut Vec<Event>, steps: std::ops::RangeInclusive<u32>) -> Fallible<()> {
    for step in steps {
        let call_id: tqa_types::ToolCallId = format!("c-{step}").parse()?;
        let item = json!({"type": "reasoning", "id": format!("rs_{step}"), "encrypted_content": "x".repeat(300)});
        let item = item.to_string();
        events.extend([
            Event::StepStarted { step, attempt: 1 },
            Event::ReasoningState {
                protocol: WireProtocol::OpenAiResponses,
                route: "test".into(),
                model: "fake-model".into(),
                bytes: u32::try_from(item.len())?,
                item: Some(ReasoningItem::new(item)?),
            },
            Event::ToolCall {
                call_id: call_id.clone(),
                name: "read_file".into(),
                arguments: json!({"path": format!("{step}.md")}),
            },
            Event::ModelCompleted {
                step,
                attempt: 1,
                finish_reason: WireFinish::ToolCalls,
            },
            Event::ToolResult {
                call_id,
                status: ToolStatus::Ok,
                content: format!("part {step} {}", "r".repeat(4000)),
                target: None,
                evidence: None,
            },
            Event::StepCompleted {
                step,
                duration_ms: 0,
            },
        ]);
    }
    Ok(())
}

/// A task with an ended run that was summarised once, by a version that didn't name the history file.
fn summarised() -> Fallible<Vec<ServerFrame>> {
    let run_id: tqa_types::RunId = "r-1".parse()?;
    let mut events = vec![
        person("read the parts"),
        Event::RunStarted {
            run_id: run_id.clone(),
        },
    ];
    steps(&mut events, 1..=4)?;
    let through = Seq::from(u64::try_from(events.len())?);
    steps(&mut events, 5..=6)?;
    events.push(Event::Compaction {
        through_seq: through,
        source: CompactionSource::Model,
        version: COMPACTION_VERSION,
        summary: CompactionSummary {
            goal: "read the parts".into(),
            ..CompactionSummary::default()
        },
        first_message_filed: false,
    });
    steps(&mut events, 7..=7)?;
    events.push(Event::RunCompleted { run_id });
    history(events)
}

struct Ran {
    outcome: Result<RunOutcome, CoreError>,
    back: Vec<ServerFrame>,
    journal: Vec<ServerFrame>,
    requests: Vec<CompletionRequest>,
}

/// Goes on with `given`: a new message, or without one the run in progress.
async fn go_on(
    given: &[ServerFrame],
    message: bool,
    script: Vec<ProviderReply>,
    cancelled: bool,
) -> Fallible<Ran> {
    let mut h = Harness::new(script, ToolRegistry::new())?;
    h.deps.route.protocol = WireProtocol::OpenAiResponses;
    h.deps.route.context_window = Some(32_768);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(given));
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let cancel = CancellationToken::new();
    if cancelled {
        cancel.cancel();
    }
    // `_directory` holds the workspace until the run is over.
    let Harness {
        directory: _directory,
        deps,
        ..
    } = h;
    let (outcome, back) = Runner::new(deps)?
        .run_owned(
            given.to_vec(),
            message.then(turn),
            cancel,
            CancellationToken::new(),
        )
        .await;
    Ok(Ran {
        outcome,
        back,
        journal: sink.frames(),
        requests: provider.requests(),
    })
}

fn text_of(request: &CompletionRequest) -> String {
    let parts = request.messages.iter().flat_map(|message| &message.content);
    parts
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// The numbers of the steps whose states a request replays.
fn replayed(request: &CompletionRequest) -> Vec<u32> {
    let parts = request.messages.iter().flat_map(|message| &message.content);
    parts
        .filter_map(|part| match part {
            ContentPart::ReasoningState(item) => {
                let item: serde_json::Value = serde_json::from_str(item).ok()?;
                item["id"].as_str()?.strip_prefix("rs_")?.parse().ok()
            }
            _ => None,
        })
        .collect()
}

// TEST: CORE-U-110
/// The events that the run was given come back as they were, whatever became of the run: without its own, whose time is only a
/// placeholder, and without the file's name that it wrote into the newest summary for itself.
#[tokio::test]
async fn core_u_110_a_run_gives_its_history_back_as_it_was() -> TestResult {
    let given = summarised()?;
    let answered = go_on(&given, true, vec![answer()], false).await?;
    assert_eq!(answered.outcome?, RunOutcome::Completed);
    assert!(
        text_of(&answered.requests[0]).contains("history.md"),
        "control: the run itself did name the file"
    );
    assert!(
        answered.journal.len() > given.len(),
        "control: the run has events of its own"
    );
    assert!(answered.back == given, "changed by a run that was answered");

    let cancelled = go_on(&given, true, vec![answer()], true).await?;
    assert_eq!(cancelled.outcome?, RunOutcome::Cancelled);
    assert!(cancelled.back == given, "changed by a cancelled run");

    let failed = go_on(&given, true, vec![http(401)], false).await?;
    assert!(matches!(failed.outcome?, RunOutcome::Failed { .. }));
    assert!(failed.back == given, "changed by a failed run");

    // Refused before it starts: a new message while a run is open.
    let open = &given[..given.len() - 1];
    let refused = go_on(open, true, vec![], false).await?;
    assert!(matches!(refused.outcome, Err(CoreError::Busy)));
    assert!(refused.back == open, "changed by a refused message");
    Ok(())
}

/// The numbers of the steps whose states `frames` still hold whole.
fn held(frames: &[ServerFrame]) -> Vec<u32> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                step,
                event: Event::ReasoningState { item: Some(_), .. },
                ..
            } => *step,
            _ => None,
        })
        .collect()
}

// TEST: CORE-U-112
/// A run that is summarised lets go of the states of the replaced steps, and of no others; the journal keeps all. What it sends
/// afterwards, and what the next run sends, is what a history with every state gives.
#[tokio::test]
async fn core_u_112_only_the_states_that_a_summary_replaced_go() -> TestResult {
    let mut events = vec![
        person("read the parts"),
        Event::RunStarted {
            run_id: "r-1".parse()?,
        },
    ];
    steps(&mut events, 1..=32)?;
    let given = history(events)?;
    let summary = serde_json::to_string(&CompactionSummary {
        goal: "read the parts".into(),
        ..CompactionSummary::default()
    })?;
    let summary = reply(vec![
        StreamChunk::TextDelta(summary),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ]);
    let ran = go_on(&given, false, vec![summary, answer()], false).await?;
    assert_eq!(ran.outcome?, RunOutcome::Completed);
    assert_eq!(ran.requests.len(), 2, "a summary, then the step");
    let through = tqa_context::summarised_through(&ran.journal).ok_or("no summary")?;
    let first_kept = given.iter().find_map(|frame| match frame {
        ServerFrame::Event { seq, step, .. } if *seq > through => *step,
        _ => None,
    });
    let first_kept = first_kept.ok_or("nothing was kept")?;
    let kept: Vec<u32> = (first_kept..=32).collect();
    assert!(first_kept > 1 && kept.len() > 1, "control: some of both");
    assert_eq!(held(&ran.back), kept, "the memory's");
    assert_eq!(replayed(&ran.requests[1]), kept, "the model's");
    assert_eq!(held(&ran.journal).len(), 32, "the journal's");
    let mut rest = given.clone();
    tqa_context::forget_states(&mut rest, Seq::ZERO, through);
    assert!(ran.back == rest, "something else changed too");

    // The next run, from the whole journal and from what the memory keeps of it.
    let mut light = ran.journal.clone();
    tqa_context::forget_states(&mut light, Seq::ZERO, through);
    assert!(held(&light).len() < held(&ran.journal).len());
    let whole = go_on(&ran.journal, true, vec![answer()], false).await?;
    let light = go_on(&light, true, vec![answer()], false).await?;
    assert_eq!(replayed(&light.requests[0]), kept);
    assert_eq!(
        request_value(&light.requests[0]),
        request_value(&whole.requests[0])
    );
    Ok(())
}
