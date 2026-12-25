//! CTX-U-023 (owner, 18 Nov 2026: after a summary, a question about something long ago must be answerable with a
//! tool): a compaction plan renders the turns it replaces as readable text, for the task's history file; and the
//! summary names that file, with a clause to search it before answering about anything earlier, only when its
//! `key_paths` hold one.
//! CTX-U-031 (found on 25 Dec 2026): no message of a person may be in neither what the model gets nor that file, however
//! often the task was summarised.
#[allow(
    dead_code,
    reason = "This suite uses only the frame builder from the shared vocabulary."
)]
#[path = "support/history.rs"]
mod support;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::error::Error;
use support::frames;
use tqa_context::{
    COMPACT_MIN_KEEP_TURNS, COMPACTION_SUMMARY_PREFIX, history_path, plan_compaction,
    plan_compaction_keeping, project, replaced_messages,
};
use tqa_types::COMPACT_KEEP_TURNS;
use tqa_types::{CompactionSource, Event, FinishReason, ToolStatus};

type TestResult = Result<(), Box<dyn Error>>;

fn user(text: &str) -> Event {
    Event::MessageUser {
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    }
}

fn step(
    number: u32,
    name: &str,
    arguments: Value,
    result: &str,
) -> Result<Vec<Event>, Box<dyn Error>> {
    let call_id: tqa_types::ToolCallId = format!("c{number}").parse()?;
    Ok(vec![
        Event::StepStarted {
            step: number,
            attempt: 1,
        },
        Event::ToolCall {
            call_id: call_id.clone(),
            name: name.into(),
            arguments,
        },
        Event::ModelCompleted {
            step: number,
            attempt: 1,
            finish_reason: FinishReason::ToolCalls,
        },
        Event::ToolResult {
            call_id,
            status: ToolStatus::Ok,
            content: result.into(),
            target: None,
            evidence: None,
        },
        Event::StepCompleted {
            step: number,
            duration_ms: 0,
        },
    ])
}

/// A first message, a middle one with a detail, then enough later turns that the middle one is summarised.
fn long_task(later: u32) -> Result<Vec<Event>, Box<dyn Error>> {
    let mut events = vec![
        user("start the report"),
        Event::RunStarted {
            run_id: "r".parse()?,
        },
    ];
    events.extend(step(
        1,
        "read_file",
        json!({"path": "plan.md"}),
        "the plan",
    )?);
    events.push(user("note: the code word is ORCHID-7"));
    events.extend(step(
        2,
        "shell",
        json!({"command": "ls reports"}),
        "q1.csv q2.csv",
    )?);
    for number in 3..3 + later {
        events.push(user(&format!("next part {number}")));
        events.extend(step(
            number,
            "read_file",
            json!({"path": format!("part{number}.md")}),
            "text",
        )?);
    }
    Ok(events)
}

// TEST: CTX-U-023
#[test]
fn ctx_u_023_the_replaced_turns_read_as_text_in_order() -> TestResult {
    let plan = plan_compaction(&frames(long_task(10)?))?.ok_or("nothing to compact")?;
    let text = plan.replaced_text();
    let word = text
        .find("the code word is ORCHID-7")
        .ok_or("the middle message isn't in the history")?;
    let call = text
        .find("ls reports")
        .ok_or("the shell call's arguments aren't there")?;
    let result = text
        .find("q1.csv q2.csv")
        .ok_or("the shell result isn't there")?;
    assert!(word < call && call < result, "in order:\n{text}");
    assert!(text.contains("shell"), "the tool's name:\n{text}");
    // Turns kept verbatim in the context aren't repeated in the history.
    assert!(
        !text.contains(&format!("next part {}", 3 + 9)),
        "the newest turn is kept, not replaced:\n{text}"
    );
    Ok(())
}

// TEST: CTX-U-023
#[test]
fn ctx_u_023_a_long_result_is_bounded_and_says_how_much_was_cut() -> TestResult {
    let mut events = long_task(10)?;
    let big = "x".repeat(40_000);
    // The middle turn's result becomes 40 KB.
    for event in &mut events {
        if let Event::ToolResult { content, .. } = event
            && content == "q1.csv q2.csv"
        {
            *content = format!("q1.csv q2.csv {big}");
        }
    }
    let plan = plan_compaction(&frames(events))?.ok_or("nothing to compact")?;
    let text = plan.replaced_text();
    assert!(text.contains("q1.csv q2.csv"), "the head is kept");
    assert!(text.len() < 30_000, "bounded: {} bytes", text.len());
    assert!(text.contains("more bytes"), "says what was cut");
    Ok(())
}

// TEST: CTX-U-023
#[test]
fn ctx_u_023_the_history_path_sits_beside_the_notes() -> TestResult {
    assert_eq!(history_path(&"c1".parse()?), ".tqa/c1/history.md");
    Ok(())
}

fn summary_text(key_paths: Vec<String>) -> Result<String, Box<dyn Error>> {
    let mut events = long_task(10)?;
    let plan = plan_compaction(&frames(events.clone()))?.ok_or("nothing to compact")?;
    let mut summary = plan.fallback;
    summary.key_paths = key_paths;
    events.push(Event::Compaction {
        through_seq: plan.through_seq,
        source: CompactionSource::Fallback,
        version: tqa_types::COMPACTION_VERSION,
        summary,
    });
    project(&frames(events))?
        .into_iter()
        .find(|message| message.text.starts_with(COMPACTION_SUMMARY_PREFIX))
        .map(|message| message.text)
        .ok_or_else(|| "no summary".into())
}

// TEST: CTX-U-023
#[test]
fn ctx_u_023_the_summary_names_the_history_file_only_when_there_is_one() -> TestResult {
    let with = summary_text(vec!["src/report.rs".into(), ".tqa/c1/history.md".into()])?;
    assert!(
        with.ends_with(
            "\nThe full text of the summarised turns is in .tqa/c1/history.md: search it (grep, then read_file) before \
             answering about anything earlier, and never guess."
        ),
        "{with}"
    );
    // A summary from before the history file (or whose write failed) reads as it always did.
    let without = summary_text(vec!["src/report.rs".into()])?;
    assert!(without.ends_with(']'), "{without}");
    assert!(!without.contains("history.md"), "{without}");
    Ok(())
}

const WORD: &str = "the code word is ORCHID-7";

/// One run: its message, `steps` steps that each read a file, and an answer; `summarised` puts a summary before that step,
/// made as the loop makes it, and gives what went into the task's history file with it.
fn whole_run(
    events: &mut Vec<Event>,
    text: &str,
    steps: u32,
    summarised: Option<u32>,
) -> Result<String, Box<dyn Error>> {
    let run_id: tqa_types::RunId = format!("r-{}", events.len() + 1).parse()?;
    let mut filed = String::new();
    events.push(user(text));
    events.push(Event::RunStarted {
        run_id: run_id.clone(),
    });
    for number in 1..=steps {
        if summarised == Some(number) {
            filed = summarise_keeping(events, COMPACT_KEEP_TURNS)?;
        }
        let path = format!("{run_id}-{number}.md");
        events.extend(step(
            number,
            "read_file",
            json!({"path": path}),
            &format!("text of {path}"),
        )?);
    }
    events.push(Event::RunCompleted { run_id });
    Ok(filed)
}

/// Adds the summary that the loop would make now (its own fallback), keeping `keep` turns; the replaced turns as the
/// history file gets them, nothing when there is nothing to replace.
fn summarise_keeping(events: &mut Vec<Event>, keep: usize) -> Result<String, Box<dyn Error>> {
    let Some(plan) = plan_compaction_keeping(&frames(events.clone()), keep)? else {
        return Ok(String::new());
    };
    let filed = plan.replaced_text();
    events.push(Event::Compaction {
        through_seq: plan.through_seq,
        source: CompactionSource::Fallback,
        version: tqa_types::COMPACTION_VERSION,
        summary: plan.fallback,
    });
    Ok(filed)
}

fn given(events: &[Event]) -> Result<String, Box<dyn Error>> {
    Ok(project(&frames(events.to_vec()))?
        .into_iter()
        .map(|message| message.text + "\n")
        .collect())
}

// TEST: CTX-U-031
/// A person's message whose own run was long enough to be summarised is pinned then: whole in what the model gets, and in
/// neither the summary nor the history file. The next summary, made in a later run, doesn't pin it any more, so it has to
/// take it up.
#[test]
fn ctx_u_031_a_message_pinned_by_one_summary_is_taken_up_by_the_next() -> TestResult {
    let mut events = Vec::new();
    whole_run(&mut events, "start the report", 1, None)?;
    let mut filed = whole_run(&mut events, WORD, 30, Some(20))?;
    // As it should be until then: pinned, so the model has it whole.
    assert!(
        given(&events)?.contains(WORD),
        "gone after the first summary"
    );
    assert!(!filed.contains(WORD), "pinned, so not replaced either");

    filed += &whole_run(&mut events, "go on with the next part", 30, Some(20))?;
    let messages = given(&events)?;
    assert!(
        messages.contains(WORD) || filed.contains(WORD),
        "after the second summary the person's message is in neither what the model gets nor the history file.\n\
         == the model gets\n{messages}\n== the history file\n{filed}"
    );
    Ok(())
}

/// A task as chance has it: each run's number of steps, and before which of them a summary is made, keeping how many turns.
fn any_task() -> impl Strategy<Value = Vec<(u32, Vec<(u32, usize)>)>> {
    let summaries = prop::collection::vec(
        (1_u32..30, COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS),
        0..4,
    );
    prop::collection::vec((0_u32..30, summaries), 1..7)
}

/// Plays `runs`; every person's message, what the model gets in the end, and all that went into the history file.
fn played(runs: &[(u32, Vec<(u32, usize)>)]) -> Result<(usize, String, String), Box<dyn Error>> {
    let (mut events, mut filed) = (Vec::new(), String::new());
    for (index, (steps, summaries)) in runs.iter().enumerate() {
        let run_id: tqa_types::RunId = format!("r-{}", events.len() + 1).parse()?;
        events.push(user(&said(index)));
        events.push(Event::RunStarted {
            run_id: run_id.clone(),
        });
        for number in 1..=*steps {
            for (_, keep) in summaries.iter().filter(|(before, _)| *before == number) {
                filed += &summarise_keeping(&mut events, *keep)?;
            }
            let path = format!("{run_id}-{number}.md");
            events.extend(step(number, "read_file", json!({"path": path}), "text")?);
        }
        events.push(Event::RunCompleted { run_id });
    }
    Ok((runs.len(), given(&events)?, filed))
}

fn said(index: usize) -> String {
    format!("message-{index}-of-the-person")
}

// TEST: CORE-E-045
/// A task that watches for days: each line that wakes it is a message as well. Only one that a summary had kept beside it
/// can have been lost, so only those are looked for in the history file, at every run's start.
#[test]
fn core_e_045_only_messages_kept_beside_a_summary_are_looked_for() -> TestResult {
    const WAKES: usize = 2_000;
    const SUMMARIES: usize = 12;
    let mut events = Vec::new();
    whole_run(&mut events, "watch the inbox", 1, None)?;
    let mut lost = String::new();
    for wake in 1..=WAKES {
        // Now and then a run long enough to be summarised while it goes; its message is the one kept beside.
        let summarised = wake % (WAKES / SUMMARIES + 1) == 100;
        let (steps, at) = if summarised {
            (12, Some(10))
        } else {
            (1, None)
        };
        if summarised && lost.is_empty() {
            lost = said(wake);
        }
        whole_run(&mut events, &said(wake), steps, at)?;
    }
    let summaries = events
        .iter()
        .filter(|event| matches!(event, Event::Compaction { .. }))
        .count();
    assert_eq!(summaries, SUMMARIES);
    let looked_for = replaced_messages(&frames(events))?;
    assert!(
        looked_for.len() <= SUMMARIES,
        "{} messages",
        looked_for.len()
    );
    assert!(
        looked_for.iter().any(|text| text.contains(&lost)),
        "{lost} isn't among {looked_for:?}"
    );
    // The last one still stands beside its summary, so nothing is missing of it.
    assert_eq!(looked_for.len(), SUMMARIES - 1);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    // TEST: CTX-U-031
    #[test]
    fn ctx_u_031_every_message_is_with_the_model_or_in_the_history_file(runs in any_task()) {
        let (messages, given, filed) =
            played(&runs).map_err(|error| TestCaseError::fail(error.to_string()))?;
        for index in 0..messages {
            let text = format!("{}\n", said(index));
            prop_assert!(
                given.contains(&text) || filed.contains(&text),
                "message {index} is in neither"
            );
            // Taken up once: a message that the file holds twice was replaced twice.
            prop_assert!(filed.matches(&text).count() <= 1, "message {index} was filed twice");
        }
    }
}
