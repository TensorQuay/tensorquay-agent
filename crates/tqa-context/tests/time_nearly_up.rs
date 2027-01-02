//! CTX-U-048: what the agent reads when its run's time is nearly up, for how long, and that the history's turns stay as they were.
use serde_json::{Value, json};
use tqa_context::project;
use tqa_types::{COMPACTION_VERSION, CompactionSummary, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type At = (Option<&'static str>, Option<u32>, Value);

const NOTICE: &str = "This run's time is nearly up";

fn journal(events: &[At]) -> Result<Vec<ServerFrame>> {
    let frame = |(at, (run, step, event)): (usize, &At)| {
        let mut frame =
            json!({"type": "event", "seq": at + 1, "ts": "2027-01-01T00:00:00Z", "event": event});
        if let Some(run) = run {
            frame["run_id"] = json!(run);
        }
        if let Some(step) = step {
            frame["step"] = json!(step);
        }
        Ok(serde_json::from_value(frame)?)
    };
    events.iter().enumerate().map(frame).collect()
}

/// A message and its run's first step, which read a file.
fn begins(run: &'static str) -> Vec<At> {
    let mut events = vec![
        (
            None,
            None,
            json!({"type": "message.user", "text": "work", "attachments": []}),
        ),
        (
            Some(run),
            None,
            json!({"type": "run.started", "run_id": run}),
        ),
    ];
    events.extend(step(run, 1));
    events
}

fn step(run: &'static str, step: u32) -> Vec<At> {
    let id = format!("{run}-{step}");
    [
        json!({"type": "step.started", "step": step, "attempt": 1}),
        json!({"type": "tool.call", "call_id": id, "name": "read_file", "arguments": {"path": "a"}}),
        json!({"type": "model.completed", "step": step, "attempt": 1, "finish_reason": "tool_calls"}),
        json!({"type": "tool.start", "call_id": id}),
        json!({"type": "tool.end", "call_id": id, "status": "ok", "duration_ms": 1}),
        json!({"type": "tool.result", "call_id": id, "status": "ok", "content": format!("result {step}"), "truncated": false}),
        json!({"type": "step.completed", "step": step, "duration_ms": 1}),
    ]
    .into_iter()
    .map(|event| (Some(run), Some(step), event))
    .collect()
}

fn warned(run: &'static str, budget: &str, used: u64, limit: u64) -> At {
    (
        Some(run),
        None,
        json!({"type": "budget.warning", "budget": budget, "used": used, "limit": limit}),
    )
}

fn texts(events: &[At]) -> Result<Vec<String>> {
    Ok(project(&journal(events)?)?
        .into_iter()
        .map(|message| message.text)
        .collect())
}

// TEST: CTX-U-048
#[test]
fn ctx_u_048_the_notice_says_what_is_left_and_what_to_do() -> Result<()> {
    for (used, limit, left) in [
        (1460, 1800, "About 5 minutes are left"),
        (1680, 1800, "About 2 minutes are left"),
        (1681, 1800, "About 119 seconds are left"),
        (50, 60, "About 10 seconds are left"),
        (61, 60, "About 0 seconds are left"),
    ] {
        let mut events = begins("r-1");
        events.push(warned("r-1", "wall_clock", used, limit));
        let said = texts(&events)?;
        let last = said.last().ok_or("nothing")?;
        assert!(last.contains(NOTICE) && last.contains(left), "{last}");
        assert!(last.contains("Save your work") && last.contains("what is left"));
        assert_eq!(said[said.len() - 2], "result 1", "below the step's results");
    }
    // The other limits' notices stay the page's own.
    for budget in ["steps", "output_tokens"] {
        let mut events = begins("r-1");
        events.push(warned("r-1", budget, 80, 100));
        assert_eq!(texts(&events)?, texts(&begins("r-1"))?);
    }
    Ok(())
}

// TEST: CTX-U-048
/// It keeps its place while the run goes on, so that the provider's cache holds, and is gone with the run, however that ends.
#[test]
fn ctx_u_048_it_stays_in_its_place_until_the_run_ends() -> Result<()> {
    let mut events = begins("r-1");
    events.push(warned("r-1", "wall_clock", 50, 60));
    let told = texts(&events)?;
    events.extend(step("r-1", 2));
    let later = texts(&events)?;
    assert_eq!(later[..told.len()], told[..]);
    assert_eq!(later.iter().filter(|text| text.contains(NOTICE)).count(), 1);
    for end in [
        json!({"type": "run.completed", "run_id": "r-1"}),
        json!({"type": "run.cancelled", "run_id": "r-1", "reason": "stopped"}),
        json!({"type": "run.failed", "run_id": "r-1", "code": "budget", "reason": "budget.wall_clock"}),
    ] {
        let mut ended = events.clone();
        ended.push((Some("r-1"), None, end));
        ended.extend(begins("r-2"));
        assert!(!texts(&ended)?.concat().contains(NOTICE));
    }
    Ok(())
}

fn summary(run: &'static str, through: usize) -> At {
    let summary = CompactionSummary {
        goal: "work".into(),
        ..CompactionSummary::default()
    };
    (
        Some(run),
        None,
        json!({"type": "compaction", "through_seq": through, "source": "model",
               "version": COMPACTION_VERSION, "summary": summary}),
    )
}

// TEST: CTX-U-048
/// It is no turn of its own. Were it one, a summary could end right before it, and the version before, which doesn't know it,
/// would refuse the whole history after going back.
#[test]
fn ctx_u_048_no_summary_ends_between_a_step_and_its_notice() {
    let mut events = begins("r-1");
    let step_ends = events.len();
    events.push(warned("r-1", "wall_clock", 50, 60));
    events.extend(step("r-1", 2));
    let summarised = |through| {
        let mut events = events.clone();
        events.push(summary("r-1", through));
        texts(&events)
    };
    assert!(summarised(step_ends).is_err());
    assert!(summarised(step_ends + 1).is_ok());
}

// TEST: CTX-U-048
/// Once a summary takes the step it came after, it stands below the newest step that there was then, and keeps that place, so
/// that the provider's cache holds, until the next summary, which changes the request before it anyway.
#[test]
fn ctx_u_048_after_a_summary_it_stands_below_the_newest_step() -> Result<()> {
    let place = |events: &[At]| -> Result<String> {
        let said = texts(events)?;
        let at: Vec<usize> = (0..said.len())
            .filter(|index| said[*index].contains(NOTICE))
            .collect();
        assert_eq!(at.len(), 1, "{said:?}");
        Ok(said[at[0] - 1].clone())
    };
    let mut events = begins("r-1");
    events.push(warned("r-1", "wall_clock", 50, 60));
    let first = events.len();
    events.extend(step("r-1", 2));
    let second = events.len();
    events.extend(step("r-1", 3));
    assert_eq!(place(&events)?, "result 1");
    events.push(summary("r-1", first));
    assert_eq!(place(&events)?, "result 3");
    events.extend(step("r-1", 4));
    assert_eq!(place(&events)?, "result 3", "it keeps its place");
    events.push(summary("r-1", second));
    assert_eq!(place(&events)?, "result 4");
    events.extend(step("r-1", 5));
    assert_eq!(place(&events)?, "result 4");
    events.push((
        Some("r-1"),
        None,
        json!({"type": "run.completed", "run_id": "r-1"}),
    ));
    assert!(!texts(&events)?.concat().contains(NOTICE));
    Ok(())
}
