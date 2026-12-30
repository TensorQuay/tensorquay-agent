//! F225 (measured on 26 Dec 2026: a paste of 60 KiB as the first message was 42.5 % of all a task sent): a first message
//! over 8 KiB is whole with the model until the task's first summary. From then on the model gets its beginning, its end
//! and where the rest is, and the history file holds the whole of it, first. CORE-E-047: what the model gets. CORE-E-048:
//! nothing is ever only half somewhere: without the file the message stays whole.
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
/// Instead of a file's text: the file can't be written (its place is taken by a folder).
const CLOSED: &str = "closed";
/// The longest first message that is never cut.
const BOUND: usize = 8 * 1024;
const FIRST: &str = "RULE-ONE: my list follows.";
const MIDDLE: &str = "RULE-TWO: never touch the folder archive.";
const LAST: &str = "RULE-THREE: end with the word HERON.";

/// A first message of exactly `bytes` bytes, a rule at its beginning, in its middle and at its end.
fn long_message(bytes: usize, filler: &str) -> String {
    let room = bytes - FIRST.len() - MIDDLE.len() - LAST.len() - 4;
    let half = filler.repeat(room / 2 / filler.len());
    let rest = "x".repeat(room - 2 * half.len());
    format!("{FIRST}\n{half}\n{MIDDLE}\n{half}{rest}\n{LAST}")
}

/// Which of the three rules a text holds.
fn rules(text: &str) -> [bool; 3] {
    [FIRST, MIDDLE, LAST].map(|rule| text.contains(rule))
}

const WHOLE: [bool; 3] = [true; 3];
const CUT: [bool; 3] = [true, false, true];

/// The first message, answered; then a second run, still going, long enough for the task's first summary.
fn until_first_summary(first: &str) -> Fallible<Vec<Event>> {
    let mut events = Vec::new();
    turn_of(&mut events, first, 1, true)?;
    turn_of(&mut events, "now the first part", 25, false)?;
    Ok(events)
}

/// A run's message and its start, then `steps` steps that each read about four kilobytes; ended with an answer, or still going.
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
                content: format!("{run_id}/{step} {}", "r".repeat(4000)),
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
    h.deps.route.context_window = Some(32_768);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(&frames));
    let path = h.directory.path().join(HISTORY);
    if filed == Some(CLOSED) {
        std::fs::create_dir_all(&path)?;
    } else if let Some(text) = filed {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        std::fs::write(&path, text)?;
    }
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let turn = message.map(|text| UserTurn {
        left_out: None,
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

// TEST: CORE-E-047
#[tokio::test]
async fn core_e_047_it_is_cut_from_the_first_summary_on_and_the_file_holds_it_whole() -> TestResult
{
    let message = long_message(24 * 1024, "entry; ");
    let first = run(until_first_summary(&message)?, None, None, true).await?;
    assert_eq!(
        rules(&first.summarising),
        WHOLE,
        "the first summary is made from the whole"
    );
    assert_eq!(rules(&first.given), CUT, "with the model after it");
    assert!(
        first.given.contains(HISTORY),
        "and the model is told where the rest is"
    );
    assert_eq!(
        first.filed.matches(message.as_str()).count(),
        1,
        "whole in the file, once"
    );

    let mut events = first.events;
    turn_of(&mut events, "now the second part", 25, true)?;
    let second = run(
        events,
        Some("which rules did I give you?"),
        Some(&first.filed),
        true,
    )
    .await?;
    assert_eq!(
        rules(&second.summarising),
        [false; 3],
        "not summarised again"
    );
    assert_eq!(rules(&second.given), CUT);
    assert_eq!(
        second.filed.matches(message.as_str()).count(),
        1,
        "{}",
        second.filed.len()
    );
    let (at, later) = (
        second.filed.find(FIRST),
        second.filed.find("now the first part"),
    );
    assert!(
        at.is_some() && at < later,
        "the file begins with it: {at:?} {later:?}"
    );
    // The journal, and so the page, has it as it was sent.
    assert!(
        second
            .events
            .iter()
            .any(|event| matches!(event, Event::MessageUser { text, .. } if *text == message))
    );
    Ok(())
}

// TEST: CORE-E-047
#[tokio::test]
async fn core_e_047_before_a_summary_it_is_whole() -> TestResult {
    let mut events = Vec::new();
    turn_of(&mut events, &long_message(24 * 1024, "entry; "), 1, true)?;
    let ran = run(events, Some("what is in the middle?"), None, false).await?;
    assert_eq!(rules(&ran.given), WHOLE);
    assert!(ran.filed.is_empty(), "nothing is filed for it");
    Ok(())
}

// TEST: CORE-E-047
#[tokio::test]
async fn core_e_047_its_own_run_keeps_it_whole() -> TestResult {
    // The summary comes while the agent works on this very message.
    let mut events = Vec::new();
    turn_of(&mut events, &long_message(24 * 1024, "entry; "), 25, false)?;
    let own = run(events, None, None, true).await?;
    assert_eq!(rules(&own.given), WHOLE, "cut while the agent works on it");
    // Nor at the next run's start: a cut there would lose the provider's cache just for it.
    let next = run(own.events, Some("and now?"), Some(&own.filed), false).await?;
    assert_eq!(rules(&next.given), WHOLE, "cut without a summary");
    // The first summary after its own run is made from the whole, and cuts it.
    let mut events = next.events;
    turn_of(&mut events, "now the second part", 25, true)?;
    let later = run(events, Some("go on"), Some(&next.filed), true).await?;
    assert_eq!(rules(&later.summarising), WHOLE);
    assert_eq!(rules(&later.given), CUT);
    let (at, part) = (later.filed.find(FIRST), later.filed.find("r-1/1"));
    assert!(
        at.is_some() && at < part,
        "the file begins with it: {at:?} {part:?}"
    );
    Ok(())
}

// TEST: CORE-E-047
#[tokio::test]
async fn core_e_047_the_bound_and_whole_characters() -> TestResult {
    let at = run(
        until_first_summary(&long_message(BOUND, "entry; "))?,
        None,
        None,
        true,
    )
    .await?;
    assert_eq!(rules(&at.given), WHOLE, "exactly the bound is never cut");
    let over = run(
        until_first_summary(&long_message(BOUND + 1, "entry; "))?,
        None,
        None,
        true,
    )
    .await?;
    assert_eq!(rules(&over.given), CUT, "one byte more is");
    // Three and four bytes a character: the cut falls between two of them, whatever stands there.
    for (filler, shift) in [
        ("\u{4f1a}", 0),
        ("\u{4f1a}", 1),
        ("\u{4f1a}", 2),
        ("\u{1f600}", 3),
    ] {
        let message = long_message(12 * 1024 + shift, filler);
        let ran = run(until_first_summary(&message)?, None, None, true).await?;
        assert_eq!(rules(&ran.given), CUT, "{filler} {shift}");
        assert!(
            !ran.given.contains('\u{fffd}'),
            "a broken character: {filler} {shift}"
        );
    }
    Ok(())
}

// TEST: CORE-E-048
#[tokio::test]
async fn core_e_048_without_the_file_it_stays_whole() -> TestResult {
    let message = long_message(24 * 1024, "entry; ");
    let closed = run(until_first_summary(&message)?, None, Some(CLOSED), true).await?;
    assert_eq!(rules(&closed.given), WHOLE, "cut, and the rest is nowhere");
    // The file can be written again: the next run makes it, and the next summary cuts the message.
    let open = run(closed.events, Some("go on"), None, false).await?;
    assert_eq!(rules(&open.given), WHOLE, "cut without a summary");
    let mut events = open.events;
    turn_of(&mut events, "now the second part", 25, true)?;
    let later = run(events, Some("go on"), Some(&open.filed), true).await?;
    assert_eq!(later.filed.matches(message.as_str()).count(), 1);
    assert_eq!(rules(&later.given), CUT);
    Ok(())
}

// TEST: CORE-E-048
#[tokio::test]
async fn core_e_048_a_file_of_an_earlier_version_gets_it_before_it_is_cut() -> TestResult {
    let message = long_message(24 * 1024, "entry; ");
    let first = run(until_first_summary(&message)?, None, None, true).await?;
    let through = first
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Compaction { through_seq, .. } => Some(*through_seq),
            _ => None,
        })
        .ok_or("no summary")?;
    // As 18.6.2 leaves it: complete by its last line, and without the first message.
    let earlier = format!(
        "# The task's summarised turns\n\n<!-- through_seq {through} -->\n## Turns summarised through event {through}\n\n\
         ### Person\n\nan earlier word\n\n<!-- complete through_seq {through} -->\n"
    );
    let mut events = first.events;
    turn_of(&mut events, "now the second part", 25, true)?;
    let ran = run(events, Some("go on"), Some(&earlier), true).await?;
    assert_eq!(
        ran.filed.matches(message.as_str()).count(),
        1,
        "the file has no whole message"
    );
    assert_eq!(rules(&ran.given), CUT);
    Ok(())
}

/// How the task's next message went, or without one the run it left open: the journal after it, and the outcome or the
/// error's words.
async fn next_message(events: Vec<Event>, text: Option<&str>) -> Fallible<(Vec<Event>, String)> {
    let frames: Vec<ServerFrame> = history(events)?;
    // Where a summary is asked for, an answer is no summary: the runtime makes its own.
    let mut h = Harness::new((0..4).map(|_| answer()).collect(), ToolRegistry::new())?;
    h.deps.route.context_window = Some(32_768);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(&frames));
    let sink = h.sink.clone();
    let turn = text.map(|text| UserTurn {
        left_out: None,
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
        .await;
    drop(directory);
    let said = match outcome {
        Ok(outcome) => format!("{outcome:?}"),
        Err(error) => error.to_string(),
    };
    Ok((sink.events(), said))
}

/// Six messages, each large enough to need a summary, and what became of each; they are all answered, each summary ends
/// behind the one before it, and a later one files the long first message.
async fn six_messages_are_answered(mut events: Vec<Event>) -> TestResult {
    let mut all = Vec::new();
    for number in 1..=6 {
        let text = format!("message {number}: {}", "n".repeat(28_000));
        let (mut after, mut said) = next_message(events, Some(&text)).await?;
        // An error leaves the run open and ends the environment: the next one goes on with it, five times.
        for _ in 0..5 {
            if said == "Completed" {
                break;
            }
            all.push(said);
            (after, said) = next_message(after, None).await?;
        }
        all.push(said);
        events = after;
    }
    assert_eq!(all, vec!["Completed"; 6]);
    let ends: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Compaction { through_seq, .. } => Some(*through_seq),
            _ => None,
        })
        .collect();
    assert!(ends.windows(2).all(|two| two[0] < two[1]), "{ends:?}");
    let filed = |event: &Event| matches!(event, Event::Compaction { first_message_filed, .. } if *first_message_filed);
    assert!(events.iter().any(filed), "a later one files it");
    Ok(())
}

/// Makes every result `more` bytes longer.
fn larger(events: &mut [Event], more: usize) {
    for event in events {
        if let Event::ToolResult { content, .. } = event {
            content.push_str(&"r".repeat(more));
        }
    }
}

// TEST: CORE-E-052
/// Its own run made a summary that kept few turns, as they were large, and the next messages need one again. The first message
/// is due to be filed then, which alone is no reason for a summary: one that ends where the last one ended is no summary.
#[tokio::test]
async fn core_e_052_the_messages_soon_after_its_own_runs_summary_are_answered() -> TestResult {
    let mut events = Vec::new();
    turn_of(&mut events, &long_message(24 * 1024, "entry; "), 5, false)?;
    larger(&mut events, 16_000);
    let own = run(events, None, None, true).await?;
    assert_eq!(rules(&own.given), WHOLE, "control: not filed yet");
    six_messages_are_answered(own.events).await
}

// TEST: CORE-E-052
/// The same right after an upgrade: the summary of a later run is an earlier version's, which filed no first message.
#[tokio::test]
async fn core_e_052_the_messages_soon_after_an_earlier_versions_summary_are_answered() -> TestResult
{
    let mut events = Vec::new();
    turn_of(&mut events, &long_message(24 * 1024, "entry; "), 1, true)?;
    let first = events.len();
    turn_of(&mut events, "now the first part", 5, false)?;
    larger(&mut events[first..], 16_000);
    let mut events = run(events, None, None, true).await?.events;
    let mut summaries = 0;
    for event in &mut events {
        if let Event::Compaction {
            first_message_filed,
            ..
        } = event
        {
            assert!(*first_message_filed, "control: this version files it");
            *first_message_filed = false;
            summaries += 1;
        }
    }
    assert_eq!(summaries, 1, "control");
    six_messages_are_answered(events).await
}
