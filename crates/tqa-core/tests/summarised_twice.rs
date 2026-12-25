//! CORE-E-044 (found on 25 Dec 2026 by reading): a person's message whose own run was summarised while it went is pinned
//! by that summary, whole beside it. The next summary, in a later run, pins another one: the message then has to be in what
//! the model gets, or in the task's history file, where the summary sends the model for anything earlier. Both summaries
//! are the loop's own, on a small window. CORE-E-045: a task that lost such a message before that was cured gets it back
//! into the file with its next run.
mod support;
use serde_json::json;
use std::{error::Error, path::Path};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, UserTurn};
use tqa_llm::{CompletionRequest, ContentPart, FinishReason, StreamChunk};
use tqa_testkit::ProviderReply;
use tqa_tools::ToolRegistry;
use tqa_types::{CompactionSummary, Event, FinishReason as WireFinish, ServerFrame, ToolStatus};

type Fallible<T> = Result<T, Box<dyn Error>>;

const HISTORY: &str = ".tqa/conversation/history.md";
const WORD: &str = "the code word is ORCHID-7";

/// A run's message and its start, then `steps` steps that each read about a kilobyte; ended with an answer, or still going.
fn turn_of(events: &mut Vec<Event>, text: &str, steps: u32, ended: bool) -> Fallible<()> {
    let run_id: tqa_types::RunId = format!("r-{}", events.len() + 1).parse()?;
    events.push(Event::MessageUser {
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    });
    events.push(Event::RunStarted {
        run_id: run_id.clone(),
    });
    for step in 1..=steps {
        let call_id: tqa_types::ToolCallId = format!("{run_id}-{step}").parse()?;
        events.extend([
            Event::StepStarted { step, attempt: 1 },
            Event::ToolCall {
                call_id: call_id.clone(),
                name: "read_file".into(),
                arguments: json!({"path": format!("{run_id}/{step}.md")}),
            },
            Event::ModelCompleted {
                step,
                attempt: 1,
                finish_reason: WireFinish::ToolCalls,
            },
            Event::ToolResult {
                call_id,
                status: ToolStatus::Ok,
                content: format!("{run_id}/{step} {}", "r".repeat(1000)),
                target: None,
                evidence: None,
            },
            Event::StepCompleted {
                step,
                duration_ms: 0,
            },
        ]);
    }
    if ended {
        events.push(Event::RunCompleted { run_id });
    }
    Ok(())
}

fn text_reply(text: &str) -> ProviderReply {
    reply(vec![
        StreamChunk::TextDelta(text.into()),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ])
}

fn text_of(request: &CompletionRequest) -> String {
    request
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(format!("{text}\n")),
            _ => None,
        })
        .collect()
}

/// What one run of the loop did: its journal, the summary's request, the step's request and the history file.
struct Ran {
    events: Vec<Event>,
    summarising: String,
    given: String,
    filed: String,
}

/// Goes on with `events`, a run still going or a new message, on a window that needs one summary first or, not
/// `summarised`, still has room; `filed` is the history file it finds.
async fn run(
    events: Vec<Event>,
    message: Option<&str>,
    filed: Option<&str>,
    summarised: bool,
) -> Fallible<Ran> {
    let frames: Vec<ServerFrame> = history(events)?;
    let summary = serde_json::to_string(&CompactionSummary {
        goal: "write the report".into(),
        ..CompactionSummary::default()
    })?;
    let mut script = vec![answer()];
    if summarised {
        script.insert(0, text_reply(&summary));
    }
    let asked = script.len();
    let mut h = Harness::new(script, ToolRegistry::new())?;
    h.deps.route.context_window = Some(8192);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(&frames));
    let path = h.directory.path().join(HISTORY);
    if let Some(text) = filed {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(&path, text)?;
    }
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let turn = message.map(|text| UserTurn {
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    });
    let Harness {
        directory, deps, ..
    } = h;
    let outcome = Runner::new(deps)?
        .run(
            &frames,
            turn,
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let requests = provider.requests();
    assert_eq!(
        requests.len(),
        asked,
        "a summary where one is due, then the step"
    );
    let filed = std::fs::read_to_string(directory.path().join(HISTORY)).unwrap_or_default();
    Ok(Ran {
        events: sink.events(),
        summarising: text_of(&requests[0]),
        given: text_of(&requests[asked - 1]),
        filed,
    })
}

// TEST: CORE-E-044
#[tokio::test]
async fn core_e_044_a_message_is_not_forgotten_after_the_second_summary() -> TestResult {
    let mut events = Vec::new();
    turn_of(&mut events, "start the report", 1, true)?;
    turn_of(&mut events, WORD, 25, false)?;
    let first = run(events, None, None, true).await?;
    // Pinned by the first summary: whole in what the model gets, so neither summarised nor filed.
    assert!(first.given.contains(WORD), "gone after the first summary");
    assert!(!first.summarising.contains(WORD) && !first.filed.contains(WORD));

    let mut events = first.events;
    turn_of(&mut events, "go on with the next part", 25, true)?;
    let second = run(
        events,
        Some("what was the code word?"),
        Some(&first.filed),
        true,
    )
    .await?;
    let found = [
        ("what the model is given", &second.given),
        ("what it is asked to summarise", &second.summarising),
        ("the history file", &second.filed),
    ]
    .map(|(name, text)| (name, text.contains(WORD)));
    // Not beside the second summary any more, so that one is made from it, and the file holds it.
    assert_eq!(
        found.map(|(_, there)| there),
        [false, true, true],
        "the person's message after the second summary: {found:?}"
    );
    assert_eq!(second.filed.matches(WORD).count(), 1, "filed once");
    Ok(())
}

// TEST: CORE-E-045
#[tokio::test]
async fn core_e_045_a_message_lost_before_is_put_back_into_the_history_file() -> TestResult {
    let mut events = Vec::new();
    turn_of(&mut events, "start the report", 1, true)?;
    turn_of(&mut events, WORD, 25, false)?;
    let first = run(events, None, None, true).await?;
    let mut events = first.events;
    turn_of(&mut events, "go on with the next part", 25, true)?;
    let second = run(events, Some("and the next"), Some(&first.filed), true).await?;
    // As an earlier version left it: everything but that message.
    let lost = second
        .filed
        .replace(&format!("### Person\n\n{WORD}\n\n"), "");
    assert!(!lost.contains(WORD) && lost.len() < second.filed.len());

    let third = run(
        second.events,
        Some("what was the code word?"),
        Some(&lost),
        false,
    )
    .await?;
    assert!(!third.given.contains(WORD), "the model has it by itself");
    assert!(
        third.given.contains(HISTORY),
        "the summary doesn't send the model to the file"
    );
    assert_eq!(third.filed.matches(WORD).count(), 1, "{}", third.filed);
    assert!(third.filed.starts_with(&lost), "what was there has changed");

    // Once is enough, and a file that lacks nothing isn't touched.
    let fourth = run(third.events, Some("thanks"), Some(&third.filed), false).await?;
    assert_eq!(fourth.filed, third.filed);
    Ok(())
}

// TEST: CORE-E-045
/// Nobody made a file here (a full workspace then, or a task from before there was one): the summary names none, so
/// nothing is written that the model wouldn't look for.
#[tokio::test]
async fn core_e_045_without_a_history_file_none_is_made() -> TestResult {
    let mut events = Vec::new();
    turn_of(&mut events, "start the report", 1, true)?;
    turn_of(&mut events, WORD, 25, true)?;
    let first = run(events, Some("go on"), None, true).await?;
    let next = run(first.events, Some("and on"), None, false).await?;
    assert_eq!(next.filed, "");
    Ok(())
}
