//! CTX-U-047: an earlier message says that its pictures and sounds were shown only where the journal proves it: a request of that
//! message's run, before the first result in it, that carried some.
use serde_json::{Value, json};
use tqa_context::{from_summary, project};
use tqa_types::{COMPACTION_VERSION, CompactionSummary, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SHOWN: &str = "You were shown the pictures and sounds among these files with this message";

/// A journal of `events`, each in its run and step when it has one.
fn journal(events: &[(Option<&str>, Option<u32>, Value)]) -> Result<Vec<ServerFrame>> {
    let frame = |(at, (run, step, event)): (usize, &(Option<&str>, Option<u32>, Value))| {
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

fn message(text: &str, file: Option<&str>) -> (Option<&'static str>, Option<u32>, Value) {
    let files: Vec<String> = file.iter().map(|name| format!("uploads/{name}")).collect();
    (
        None,
        None,
        json!({"type": "message.user", "text": text, "attachments": files}),
    )
}

/// The count of a request that carried `images` tokens of pictures and sounds; an older journal has none.
fn counted(images: Option<u64>) -> Value {
    let mut usage = json!({"type": "usage", "prompt_tokens": 10, "completion_tokens": 5, "cached_tokens": null,
                           "reasoning_tokens": null});
    if let Some(images) = images {
        usage["estimated_input"] = json!(100);
        usage["estimated_images"] = json!(images);
        usage["estimated_route"] = json!("local");
    }
    usage
}

/// A run of two steps, a reading and an answer, whose requests carried `images`.
fn run(
    id: &'static str,
    images: [Option<u64>; 2],
) -> Vec<(Option<&'static str>, Option<u32>, Value)> {
    let call = format!("call-{id}");
    let mut events = vec![(Some(id), None, json!({"type": "run.started", "run_id": id}))];
    let mut add = |step: u32, event: Value| events.push((Some(id), Some(step), event));
    let done = |step: u32, finish: &str| json!({"type": "model.completed", "step": step, "attempt": 1, "finish_reason": finish});
    let started = |step: u32| json!({"type": "step.started", "step": step, "attempt": 1});
    let ended = |step: u32| json!({"type": "step.completed", "step": step, "duration_ms": 1});
    add(1, started(1));
    add(
        1,
        json!({"type": "tool.call", "call_id": call, "name": "read_file", "arguments": {"path": "b.png"}}),
    );
    add(1, counted(images[0]));
    add(1, done(1, "tool_calls"));
    add(
        1,
        json!({"type": "tool.result", "call_id": call, "status": "ok", "content": "a picture"}),
    );
    add(1, ended(1));
    add(2, started(2));
    add(
        2,
        json!({"type": "text.delta", "text": format!("the answer of {id}")}),
    );
    add(2, counted(images[1]));
    add(2, done(2, "stop"));
    add(2, ended(2));
    events.push((
        Some(id),
        None,
        json!({"type": "run.completed", "run_id": id}),
    ));
    events
}

/// Which of the person's messages say that their files were shown.
fn say_so(frames: &[ServerFrame]) -> Result<Vec<bool>> {
    Ok(project(frames)?
        .iter()
        .filter(|message| message.role == tqa_context::Role::User)
        .map(|message| message.text.contains(SHOWN))
        .collect())
}

// TEST: CTX-U-047
#[test]
fn ctx_u_047_only_a_count_before_the_first_result_proves_it() -> Result<()> {
    for (images, file, shown) in [
        ([Some(1600), Some(1600)], "a.png", true),
        ([Some(1600), Some(0)], "a.JPG", true),
        ([Some(32), Some(32)], "voice.ogg", true),
        // Only after the result: the picture that was read, not the message's own.
        ([Some(0), Some(1600)], "a.png", false),
        ([None, None], "a.png", false),
        // Something went out, from an earlier run perhaps; a PDF isn't sent with its message.
        ([Some(1600), Some(1600)], "paper.pdf", false),
        ([Some(1600), Some(1600)], "png", false),
    ] {
        let mut events = vec![message("one", Some(file))];
        events.extend(run("r-1", images));
        events.push(message("two", None));
        let said = say_so(&journal(&events)?)?;
        assert_eq!(said, [shown, false], "{file} {images:?}");
    }
    Ok(())
}

// TEST: CTX-U-047
/// Each message has the proof of its own run, and the one whose run goes has its files still.
#[test]
fn ctx_u_047_each_message_goes_by_its_own_run() -> Result<()> {
    let mut events = vec![message("one", Some("a.png"))];
    events.extend(run("r-1", [Some(0), Some(0)]));
    events.push(message("two", Some("b.png")));
    events.extend(run("r-2", [Some(1600), Some(1600)]));
    events.push(message("three", Some("c.png")));
    let third = run("r-3", [Some(1600), Some(1600)]);
    events.extend_from_slice(&third[..third.len() - 1]);
    assert_eq!(say_so(&journal(&events)?)?, [false, true, false]);
    events.extend_from_slice(&third[third.len() - 1..]);
    events.push(message("four", None));
    assert_eq!(say_so(&journal(&events)?)?, [false, true, true, false]);
    Ok(())
}

// TEST: CTX-U-047
/// A shortened history has its first message without that message's run, so without the proof: beside a summary the line isn't
/// there, in the whole journal either, and both read the same. What came after the summary keeps its line.
#[test]
fn ctx_u_047_a_shortened_history_reads_as_the_whole_one() -> Result<()> {
    let summary = CompactionSummary {
        goal: "look at pictures".into(),
        ..CompactionSummary::default()
    };
    let mut events = vec![message("one", Some("a.png"))];
    events.extend(run("r-1", [Some(1600), Some(1600)]));
    // A cut begins with the run before the summary's boundary.
    events.push(message("two", None));
    events.extend(run("r-2", [Some(0), Some(0)]));
    let through = events.len();
    events.push(message("three", Some("b.png")));
    let third = run("r-3", [Some(1600), Some(1600)]);
    events.push(third[0].clone());
    events.push((
        Some("r-3"),
        None,
        json!({"type": "compaction", "through_seq": through, "source": "model",
        "version": COMPACTION_VERSION, "summary": summary}),
    ));
    events.extend_from_slice(&third[1..]);
    events.push(message("four", None));
    let whole = journal(&events)?;
    let cut = from_summary(&whole).ok_or("not cut")?;
    assert!(cut.len() < whole.len());
    assert_eq!(project(&cut)?, project(&whole)?);
    let text: Vec<String> = project(&whole)?
        .into_iter()
        .map(|message| message.text)
        .collect();
    let of = |file: &str| {
        text.iter()
            .find(|text| text.contains(file))
            .map(|text| text.contains(SHOWN))
    };
    assert_eq!(
        (of("a.png"), of("b.png")),
        (Some(false), Some(true)),
        "{text:?}"
    );
    Ok(())
}
