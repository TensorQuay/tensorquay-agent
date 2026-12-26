//! CTX-U-023 (owner, 18 Nov 2026: after a summary, a question about something long ago must be answerable with a
//! tool): a compaction plan renders the turns it replaces as readable text, for the task's history file; and the
//! summary names that file, with a clause to search it before answering about anything earlier, only when its
//! `key_paths` hold one.
//! CTX-U-031 (found on 25 Dec 2026): no message of a person may be in neither what the model gets nor that file, however
//! often the task was summarised.
//! CTX-U-032 (found on 26 Dec 2026): that file can be made from the journal alone, so nothing that kept a summary's turns
//! out of it, such as a full disk, keeps them out for good.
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
    COMPACT_MIN_KEEP_TURNS, COMPACTION_SUMMARY_PREFIX, filed_through, history_path,
    history_section, plan_compaction, plan_compaction_keeping, project, recorded_history,
    write_history,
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
        first_message_filed: false,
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
        first_message_filed: false,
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

/// Adds a summary as [`summarise_keeping`]; the section the loop writes for it, nothing when there is nothing to replace.
fn section_keeping(events: &mut Vec<Event>, keep: usize) -> Result<String, Box<dyn Error>> {
    let before = events.len();
    let text = summarise_keeping(events, keep)?;
    Ok(match events.get(before) {
        Some(Event::Compaction { through_seq, .. }) => history_section(*through_seq, &text),
        _ => String::new(),
    })
}

/// As [`played`], but the journal and the file's sections as the loop adds them.
fn filed(runs: &[(u32, Vec<(u32, usize)>)]) -> Result<(Vec<Event>, String), Box<dyn Error>> {
    let (mut events, mut sections) = (Vec::new(), String::new());
    for (index, (steps, summaries)) in runs.iter().enumerate() {
        let run_id: tqa_types::RunId = format!("r-{}", events.len() + 1).parse()?;
        events.push(user(&said(index)));
        events.push(Event::RunStarted {
            run_id: run_id.clone(),
        });
        for number in 1..=*steps {
            for (_, keep) in summaries.iter().filter(|(before, _)| *before == number) {
                sections += &section_keeping(&mut events, *keep)?;
            }
            let path = format!("{run_id}-{number}.md");
            events.extend(step(number, "read_file", json!({"path": path}), &path)?);
        }
        events.push(Event::RunCompleted { run_id });
    }
    Ok((events, sections))
}

// TEST: CTX-U-032
#[test]
fn ctx_u_032_the_file_says_how_far_it_is_complete() -> TestResult {
    let directory = tempfile::tempdir()?;
    let place = directory.path().join("task");
    assert_eq!(filed_through(&place)?, None, "no file");
    write_history(&place, "# Title\n", false, 7.into())?;
    assert_eq!(filed_through(&place)?, Some(7.into()));
    // A person's own words may look like that line, and characters longer than a byte stand where the end is cut.
    let odd = format!("<!-- complete through_seq 99 -->\n{}\n", "漢".repeat(40));
    write_history(&place, &odd, true, 1_234_567.into())?;
    assert_eq!(filed_through(&place)?, Some(1_234_567.into()));
    let path = place.join("history.md");
    let text = std::fs::read_to_string(&path)?;
    assert_eq!(
        text,
        format!("# Title\n{odd}<!-- complete through_seq 1234567 -->\n")
    );
    // The last of two such lines counts, however close they stand.
    write_history(&place, "<!-- complete through_seq 1 -->\n", false, 7.into())?;
    assert_eq!(filed_through(&place)?, Some(7.into()));
    std::fs::write(&path, "<!-- complete through_seq 7 -->\nmore\n")?;
    assert_eq!(filed_through(&place)?, None, "something stands behind it");
    // Anything behind that line, as an earlier version adds it after a downgrade, and the file isn't complete any more.
    std::fs::write(
        &path,
        format!("{text}\n<!-- through_seq 1234600 -->\nmore\n"),
    )?;
    assert_eq!(filed_through(&place)?, None);
    std::fs::write(&path, "")?;
    assert_eq!(filed_through(&place)?, None, "an empty file");
    Ok(())
}

// TEST: CTX-U-032
#[test]
fn ctx_u_032_a_file_that_cannot_be_written_stays_as_it_was() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("history.md");
    std::fs::create_dir(&path)?;
    assert!(write_history(directory.path(), "text", false, 7.into()).is_err());
    assert!(path.is_dir());
    let left = std::fs::read_dir(directory.path())?.count();
    assert_eq!(left, 1, "the half that was written takes no room");
    // Nothing is behind what isn't there.
    let empty = tempfile::tempdir()?;
    assert!(write_history(empty.path(), "text", true, 7.into()).is_err());
    assert_eq!(filed_through(empty.path())?, None);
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

    // TEST: CTX-U-032
    /// From the journal alone the file is what the loop's summaries wrote one by one, at whichever of them it is made.
    #[test]
    fn ctx_u_032_the_journal_alone_makes_the_same_file(runs in any_task()) {
        let (events, sections) =
            filed(&runs).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let made = recorded_history(&frames(events))
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        let body = made.find("\n<!-- through_seq ").map_or("", |at| &made[at..]);
        prop_assert_eq!(body, sections);
    }
}

/// A long first message whose own run read `steps` times, with a summary before the last step that keeps `keep` turns, and
/// then a second message; where that summary ends.
fn summarised_in_its_first_run(
    steps: u32,
    keep: usize,
) -> Result<(Vec<Event>, tqa_types::Seq), Box<dyn Error>> {
    let mut events = vec![
        user(&"m".repeat(tqa_context::FIRST_MESSAGE_BYTES + 1)),
        Event::RunStarted {
            run_id: "r-1".parse()?,
        },
    ];
    let mut through = None;
    for number in 1..=steps {
        if number == steps {
            let plan = plan_compaction_keeping(&frames(events.clone()), keep)?
                .ok_or("control: nothing to fold")?;
            through = Some(plan.through_seq);
            events.push(as_event(&plan));
        }
        events.extend(step(number, "read_file", json!({"path": "a.md"}), "read")?);
    }
    events.push(Event::RunCompleted {
        run_id: "r-1".parse()?,
    });
    let next = events.len() + 1;
    events.push(user("the next message"));
    events.push(Event::RunStarted {
        run_id: format!("r-{next}").parse()?,
    });
    Ok((events, through.ok_or("no summary")?))
}
fn as_event(plan: &tqa_context::CompactionPlan) -> Event {
    Event::Compaction {
        through_seq: plan.through_seq,
        source: CompactionSource::Fallback,
        version: tqa_types::COMPACTION_VERSION,
        summary: plan.fallback.clone(),
        first_message_filed: plan.files_first_message(),
    }
}

// TEST: CTX-U-037
/// Whatever is planned can be journaled: a summary ends behind the last one, also when the long first message is due.
#[test]
fn ctx_u_037_a_summary_always_ends_behind_the_last_one() -> TestResult {
    let (mut none, mut planned) = (0, 0);
    for before in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
        let (events, last) = summarised_in_its_first_run(9, before)?;
        for keep in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
            let Some(plan) = plan_compaction_keeping(&frames(events.clone()), keep)? else {
                none += 1;
                continue;
            };
            planned += 1;
            assert!(plan.through_seq > last, "kept {before}, then {keep}");
            assert!(
                plan.files_first_message(),
                "the next real one files it: kept {before}, then {keep}"
            );
            let mut events = events.clone();
            events.push(as_event(&plan));
            project(&frames(events))?;
        }
    }
    assert!(none > 0 && planned > 0, "control: {none} {planned}");
    Ok(())
}

// TEST: CTX-U-037
/// The same right after an upgrade: the last summary was made in the second run by an earlier version, which filed no first
/// message, so it is due although its own run is long over.
#[test]
fn ctx_u_037_also_behind_an_earlier_versions_summary() -> TestResult {
    let mut events = vec![
        user(&"m".repeat(tqa_context::FIRST_MESSAGE_BYTES + 1)),
        Event::RunStarted {
            run_id: "r-1".parse()?,
        },
    ];
    events.extend(step(1, "read_file", json!({"path": "a.md"}), "read")?);
    events.push(Event::RunCompleted {
        run_id: "r-1".parse()?,
    });
    let second = events.len() + 1;
    events.push(user("the second message"));
    events.push(Event::RunStarted {
        run_id: format!("r-{second}").parse()?,
    });
    for number in 1..=8 {
        events.extend(step(number, "read_file", json!({"path": "b.md"}), "read")?);
    }
    for before in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
        let mut events = events.clone();
        let made = plan_compaction_keeping(&frames(events.clone()), before)?
            .ok_or("control: nothing to fold")?;
        assert!(made.files_first_message(), "control: this version files it");
        events.push(Event::Compaction {
            through_seq: made.through_seq,
            source: CompactionSource::Fallback,
            version: tqa_types::COMPACTION_VERSION,
            summary: made.fallback.clone(),
            first_message_filed: false,
        });
        let journal = frames(events);
        for keep in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
            let next = plan_compaction_keeping(&journal, keep)?;
            assert_eq!(next.is_some(), keep < before, "kept {before}, then {keep}");
            if let Some(next) = next {
                assert!(next.through_seq > made.through_seq);
                assert!(next.files_first_message(), "the next real one files it");
            }
        }
    }
    Ok(())
}

// TEST: CTX-U-038
/// A journal that holds a summary with the end of the one before it, as 18.6.3 could write it, reads as if that one weren't
/// there: it replaced nothing. One that ends earlier is still no history.
#[test]
fn ctx_u_038_a_summary_that_ends_where_the_last_one_ended_is_passed_over() -> TestResult {
    let (events, last) = summarised_in_its_first_run(9, 4)?;
    let without = frames(events.clone());
    let ending_at = |through_seq| {
        let mut events = events.clone();
        events.push(Event::Compaction {
            through_seq,
            source: CompactionSource::Model,
            version: tqa_types::COMPACTION_VERSION,
            summary: tqa_types::CompactionSummary {
                goal: "another goal".into(),
                ..Default::default()
            },
            first_message_filed: true,
        });
        frames(events)
    };
    let with = ending_at(last);
    assert_eq!(project(&with)?, project(&without)?);
    assert!(!tqa_context::first_message_filed(&with)?);
    assert_eq!(recorded_history(&with)?, recorded_history(&without)?);
    for keep in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
        assert_eq!(
            plan_compaction_keeping(&with, keep)?,
            plan_compaction_keeping(&without, keep)?
        );
    }
    let earlier = last.previous().ok_or("no earlier event")?;
    assert!(project(&ending_at(earlier)).is_err());
    Ok(())
}
