//! CORE-E-044 (found on 25 Dec 2026 by reading): a person's message whose own run was summarised while it went is pinned
//! by that summary, whole beside it. The next summary, in a later run, pins another one: the message then has to be in what
//! the model gets, or in the task's history file, where the summary sends the model for anything earlier. Both summaries
//! are the loop's own, on a small window. CORE-E-045: a task that lost such a message before that was cured gets it back
//! into the file with its next run. CORE-E-046: whatever kept a summary's turns out of the file, a full disk or a closed
//! folder, they are in it as soon as it can be written again, from the journal.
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
    // As an earlier version left it: everything but that message, and no line that says how far it is complete.
    let lost = unmarked(&second.filed).replace(&format!("### Person\n\n{WORD}\n\n"), "");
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
    // In its place, in order: behind a later word, an earlier one would read as the last.
    assert_eq!(third.filed, second.filed);

    // Once is enough, and a file that lacks nothing isn't touched.
    let fourth = run(third.events, Some("thanks"), Some(&third.filed), false).await?;
    assert_eq!(fourth.filed, third.filed);
    Ok(())
}

// TEST: CORE-E-045
/// A task without a file (a full workspace then, or a task from before there was one) gets it too.
#[tokio::test]
async fn core_e_045_without_a_history_file_one_is_made() -> TestResult {
    let mut events = Vec::new();
    turn_of(&mut events, "start the report", 1, true)?;
    turn_of(&mut events, "write the first part", 25, true)?;
    let first = run(events, Some("go on"), None, true).await?;
    let next = run(first.events, Some("and on"), None, false).await?;
    assert!(!first.filed.is_empty());
    assert_eq!(next.filed, first.filed);
    Ok(())
}

/// The sections of a history file, by the event each ends with.
fn sections(filed: &str) -> Vec<u64> {
    filed
        .lines()
        .filter_map(|line| line.strip_prefix("<!-- through_seq ")?.strip_suffix(" -->"))
        .filter_map(|number| number.parse().ok())
        .collect()
}

/// A task summarised twice, in two runs of which the first tells the code word; the file can't be written for the
/// summaries that `closed` names.
async fn twice(closed: [bool; 2]) -> Fallible<(Ran, Ran)> {
    let mut events = Vec::new();
    turn_of(&mut events, "start the report", 1, true)?;
    turn_of(&mut events, WORD, 2, true)?;
    turn_of(&mut events, "write the first part", 25, true)?;
    let place = |closed: bool, filed: String| if closed { CLOSED.into() } else { filed };
    let first = run(events, Some("go on"), closed[0].then_some(CLOSED), true).await?;
    let mut events = first.events.clone();
    turn_of(&mut events, "write the next part", 25, true)?;
    let filed = place(closed[1], first.filed.clone());
    let second = run(events, Some("and the next"), Some(&filed), true).await?;
    Ok((first, second))
}

// TEST: CORE-E-046
#[tokio::test]
async fn core_e_046_what_could_not_be_written_is_there_with_the_next_summary() -> TestResult {
    let (_, open) = twice([false, false]).await?;
    let (first, second) = twice([true, false]).await?;
    assert_eq!(first.filed, "", "it was closed");
    assert!(
        !first.given.contains(HISTORY),
        "the summary names a file that there isn't"
    );
    assert!(second.given.contains(HISTORY));
    assert_eq!(
        second.filed, open.filed,
        "not as if it could always have been written"
    );
    assert_eq!(second.filed.matches(WORD).count(), 1);
    assert_eq!(sections(&second.filed).len(), 2);
    Ok(())
}

// TEST: CORE-E-046
/// Also without another summary: before the next run's first step.
#[tokio::test]
async fn core_e_046_the_next_run_brings_it_without_a_summary() -> TestResult {
    let (_, open) = twice([false, false]).await?;
    // Closed for both, or only for the second.
    for closed in [[true, true], [false, true]] {
        let (_, second) = twice(closed).await?;
        // The second run found no file at all, or the one the first had left.
        for left in [None, Some(open.filed.as_str())] {
            let left = left.map(first_section);
            let next = run(second.events.clone(), Some("go on"), left.as_deref(), false).await?;
            assert_eq!(next.filed, open.filed, "{closed:?}");
            // The summary that stands was made without the file, and is the only one to tell the model of it.
            assert!(
                next.given.contains(HISTORY),
                "{closed:?}: the file is there, and nothing sends the model to it"
            );
        }
    }
    Ok(())
}

// TEST: CORE-E-072
/// The file keeps its place among the summary's paths. Named anew at their end, each run began with a summary other than the
/// run before had ended with, and what the provider had cached behind it was paid for again (found by a review on 30 Dec 2026).
#[tokio::test]
async fn core_e_072_the_file_keeps_its_place_among_the_paths() -> TestResult {
    let (_, second) = twice([false, false]).await?;
    let mut events = second.events;
    let paths = events
        .iter_mut()
        .rev()
        .find_map(|event| match event {
            Event::Compaction { summary, .. } => Some(&mut summary.key_paths),
            _ => None,
        })
        .ok_or("no summary")?;
    assert_eq!(paths.last().map(String::as_str), Some(HISTORY), "control");
    paths.push("notes/last.md".into());
    let next = run(events, Some("go on"), Some(&second.filed), false).await?;
    assert_eq!(next.filed, second.filed, "control: the file is complete");
    let (file, last) = (next.given.find(HISTORY), next.given.find("notes/last.md"));
    assert!(last.is_some(), "control: {}", next.given);
    assert!(
        file.is_some() && file < last,
        "named anew behind the other path"
    );
    Ok(())
}

// TEST: CORE-E-046
/// Nothing sends the model to a file that still can't be written.
#[tokio::test]
async fn core_e_046_a_file_that_is_still_not_there_is_not_named() -> TestResult {
    let (_, second) = twice([true, true]).await?;
    let next = run(second.events, Some("go on"), Some(CLOSED), false).await?;
    assert!(!next.given.contains(HISTORY));
    Ok(())
}

// TEST: CORE-E-046
/// An earlier version went on behind a gap: the later section is there, the earlier one isn't.
#[tokio::test]
async fn core_e_046_a_gap_in_the_middle_is_filled_in_order() -> TestResult {
    let (_, second) = twice([false, false]).await?;
    let [first, last] = sections(&second.filed)[..] else {
        return Err("two sections".into());
    };
    let from = second
        .filed
        .find(&format!("\n<!-- through_seq {first} -->"));
    let to = second.filed.find(&format!("\n<!-- through_seq {last} -->"));
    let (from, to) = from.zip(to).ok_or("no sections")?;
    let gap = format!("{}{}", &second.filed[..from], unmarked(&second.filed[to..]));
    assert!(!gap.contains(WORD));
    let next = run(second.events, Some("go on"), Some(&gap), false).await?;
    assert_eq!(next.filed, second.filed);
    Ok(())
}

/// A history file as an earlier version left it: without the line that says how far it is complete.
fn unmarked(filed: &str) -> String {
    filed
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("<!-- complete through_seq "))
        .collect()
}

/// A history file up to the end of its first section.
fn first_section(filed: &str) -> String {
    let end = filed.rfind("\n<!-- through_seq ").unwrap_or(filed.len());
    filed[..end].to_owned()
}

// TEST: CORE-E-046
/// A task that is woken all day: a file that is complete is neither read through nor written.
#[tokio::test]
async fn core_e_046_a_complete_file_is_left_alone() -> TestResult {
    let (_, second) = twice([false, false]).await?;
    // Something in the middle that a rewriting would take away.
    let changed = second.filed.replacen("### Person", "### A person", 1);
    assert_ne!(changed, second.filed);
    let next = run(second.events, Some("go on"), Some(&changed), false).await?;
    assert_eq!(next.filed, changed);
    Ok(())
}

// TEST: CORE-E-046
/// A summary wrote its section and stopped before it was journaled; the one made instead replaces more turns.
#[tokio::test]
async fn core_e_046_a_section_without_its_summary_does_not_stay() -> TestResult {
    let mut events = Vec::new();
    turn_of(&mut events, "start the report", 1, true)?;
    turn_of(&mut events, WORD, 2, true)?;
    turn_of(&mut events, "write the first part", 25, true)?;
    let stopped = run(events.clone(), Some("go on"), None, true).await?;
    turn_of(&mut events, "write the next part", 2, true)?;
    let next = run(events, Some("go on"), Some(&stopped.filed), true).await?;
    assert_ne!(sections(&next.filed), sections(&stopped.filed));
    assert_eq!(sections(&next.filed).len(), 1, "{}", next.filed);
    assert_eq!(next.filed.matches(WORD).count(), 1);
    Ok(())
}
