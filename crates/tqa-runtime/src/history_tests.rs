//! RT-I-118: what the memory lets go of doesn't count against the history's limit, also while a run has the frames.
use super::Kept;
use crate::{RuntimeError, RuntimeLimits};
use serde_json::{Value, json};
use tqa_types::{Seq, ServerFrame};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn frame(seq: u64, event: &Value) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    let frame = json!({"type": "event", "seq": seq, "run_id": "r-1", "step": 1, "ts": "2002-01-01T00:00:00Z", "event": event});
    Ok(ServerFrame::parse(&serde_json::to_vec(&frame)?)?)
}
fn state(bytes: usize) -> Value {
    let item = json!({"type": "reasoning", "encrypted_content": "x".repeat(bytes)}).to_string();
    json!({"type": "reasoning.state", "protocol": "openai_responses", "route": "r", "model": "m", "bytes": item.len(), "item": item})
}
fn output(bytes: usize) -> Value {
    json!({"type": "tool.output", "call_id": "c-1", "chunk": 0, "last": true, "data": "x".repeat(bytes)})
}
fn summary(through: u64) -> Value {
    json!({"type": "compaction", "through_seq": through, "source": "model", "version": 1,
        "summary": {"goal": "g", "done": [], "pending": [], "decisions": [], "key_paths": [], "open_errors": []}})
}
fn text(kept: &Kept) -> Result<String, serde_json::Error> {
    serde_json::to_string(kept.frames())
}

// TEST: RT-I-118
#[test]
fn rt_i_118_the_count_follows_what_is_kept() -> TestResult {
    let limits = RuntimeLimits {
        history_bytes: 20_000,
        ..RuntimeLimits::RECOMMENDED
    };
    let mut kept = Kept::new();
    // An output of any length takes its event's own few bytes only.
    kept.push(frame(1, &output(16_000))?, limits)?;
    kept.push(frame(2, &output(16_000))?, limits)?;
    kept.push(frame(3, &state(8_000))?, limits)?;
    kept.push(frame(4, &state(8_000))?, limits)?;
    assert_eq!(kept.frames().len(), 4, "every event is still there");
    assert!(!text(&kept)?.contains("\"data\":\"x"));
    // A run has them when a summary replaces the first state: its room is free again, the second one's isn't.
    let given = kept.take();
    kept.push(frame(5, &summary(3))?, limits)?;
    kept.push(frame(6, &state(8_000))?, limits)?;
    assert!(matches!(
        kept.push(frame(7, &state(8_000))?, limits),
        Err(RuntimeError::HistoryFull)
    ));
    kept.give_back(given)?;
    assert_eq!(kept.frames().len(), 6);
    Ok(())
}

// TEST: RT-I-118
#[test]
fn rt_i_118_a_load_lets_go_of_each_summary_s_states() -> TestResult {
    let mut kept = Kept::new();
    for (seq, event) in [
        (1, state(100)),
        (2, state(100)),
        (3, summary(1)),
        (4, state(100)),
        (5, summary(2)),
    ] {
        kept.push(frame(seq, &event)?, RuntimeLimits::RECOMMENDED)?;
    }
    let whole = |seq: usize| -> Result<bool, serde_json::Error> {
        Ok(serde_json::to_value(&kept.frames()[seq - 1])?["event"]["item"].is_string())
    };
    // The second was kept by the first summary and replaced by the next.
    assert_eq!([whole(1)?, whole(2)?, whole(4)?], [false, false, true]);
    Ok(())
}

// TEST: RT-I-117
#[test]
fn rt_i_117_a_history_that_lacks_something_is_refused() -> TestResult {
    let limits = RuntimeLimits::RECOMMENDED;
    let filled = || -> Result<Kept, Box<dyn std::error::Error>> {
        let mut kept = Kept::new();
        for seq in 1..=3 {
            kept.push(frame(seq, &output(1))?, limits)?;
        }
        Ok(kept)
    };
    let mut kept = filled()?;
    let given = kept.take();
    kept.push(frame(4, &output(1))?, limits)?;
    kept.give_back(given)?;
    let order: Vec<_> = kept.frames().iter().filter_map(super::sequence).collect();
    assert_eq!(order, (1..=4).map(Seq::from).collect::<Vec<_>>());
    for journaled_since in [false, true] {
        let mut kept = filled()?;
        let mut given = kept.take();
        given.pop();
        if journaled_since {
            kept.push(frame(4, &output(1))?, limits)?;
        }
        assert!(matches!(kept.give_back(given), Err(RuntimeError::History)));
    }
    Ok(())
}

/// `count` runs of twelve steps, each summed up before its ninth.
fn journal(count: u64) -> Result<Vec<ServerFrame>, Box<dyn std::error::Error>> {
    let mut frames: Vec<ServerFrame> = Vec::new();
    let add = |frames: &mut Vec<ServerFrame>, run: &str, step: u64, event: &Value| {
        let mut frame = json!({"type": "event", "seq": frames.len() + 1, "ts": "2002-01-01T00:00:00Z", "event": event});
        if !run.is_empty() {
            frame["run_id"] = run.into();
        }
        if step > 0 {
            frame["step"] = step.into();
        }
        serde_json::to_vec(&frame)
            .map_err(Box::<dyn std::error::Error>::from)
            .and_then(|frame| {
                frames.push(ServerFrame::parse(&frame)?);
                Ok(())
            })
    };
    for _ in 0..count {
        let run = format!("r-{}", frames.len() + 1);
        add(
            &mut frames,
            "",
            0,
            &json!({"type": "message.user", "text": "go on", "attachments": []}),
        )?;
        add(
            &mut frames,
            &run,
            0,
            &json!({"type": "run.started", "run_id": run}),
        )?;
        for step in 1..=12 {
            if step == 9 {
                let plan =
                    tqa_context::plan_compaction_keeping(&frames, 6)?.ok_or("nothing to fold")?;
                let summary = serde_json::to_value(&plan.fallback)?;
                add(
                    &mut frames,
                    &run,
                    step - 1,
                    &json!({"type": "compaction", "through_seq": plan.through_seq, "source": "fallback", "version": 1, "summary": summary}),
                )?;
            }
            let call = format!("{run}-{step}");
            for event in [
                json!({"type": "step.started", "step": step, "attempt": 1}),
                json!({"type": "tool.call", "call_id": call, "name": "read_file", "arguments": {"path": "a.md"}}),
                json!({"type": "model.completed", "step": step, "attempt": 1, "finish_reason": "tool_calls"}),
                json!({"type": "tool.result", "call_id": call, "status": "ok", "content": "read"}),
                json!({"type": "step.completed", "step": step, "duration_ms": 1}),
            ] {
                add(&mut frames, &run, step, &event)?;
            }
        }
        add(
            &mut frames,
            &run,
            0,
            &json!({"type": "run.completed", "run_id": run}),
        )?;
    }
    Ok(frames)
}

/// What the kept frames are, and what they count, one by one.
fn right(kept: &Kept, whole: &[ServerFrame]) -> TestResult {
    let cut = tqa_context::from_summary(whole).unwrap_or_else(|| whole.to_vec());
    assert_eq!(kept.frames(), cut);
    let mut again = Kept::new();
    for frame in cut {
        again.push(frame, RuntimeLimits::RECOMMENDED)?;
    }
    assert_eq!((kept.count, kept.bytes), (again.count, again.bytes));
    assert_eq!(kept.count, kept.frames().len());
    Ok(())
}

// TEST: RT-I-123
/// With each summary the memory lets go of what lies before the task's end, while it is loaded as well: a task of many runs takes
/// no more than one of a few, and its limits don't count what is gone.
#[test]
fn rt_i_123_the_memory_keeps_the_end_of_the_task() -> TestResult {
    let (short, long) = (journal(4)?, journal(40)?);
    let limits = RuntimeLimits {
        history_frames: 300,
        ..RuntimeLimits::RECOMMENDED
    };
    let filled = |whole: &[ServerFrame]| -> Result<Kept, Box<dyn std::error::Error>> {
        let mut kept = Kept::new();
        for (at, frame) in whole.iter().enumerate() {
            kept.push(frame.clone(), limits)?;
            if at % 97 == 0 {
                right(&kept, &whole[..=at])?;
            }
        }
        right(&kept, whole)?;
        Ok(kept)
    };
    let (few, many) = (filled(&short)?, filled(&long)?);
    assert_eq!(few.count, many.count);
    assert!(many.count * 10 < long.len(), "control: {}", many.count);
    Ok(())
}

// TEST: RT-I-123
/// A run has the frames when its own summary comes: they are cut once it gives them back.
#[test]
fn rt_i_123_what_a_run_has_is_cut_when_it_comes_back() -> TestResult {
    let whole = journal(6)?;
    let limits = RuntimeLimits::RECOMMENDED;
    // The sixth run's message is where it begins.
    let begin = whole.len() / 6 * 5;
    let mut kept = Kept::new();
    for frame in &whole[..begin] {
        kept.push(frame.clone(), limits)?;
    }
    let given = kept.take();
    for frame in &whole[begin..] {
        kept.push(frame.clone(), limits)?;
    }
    assert_eq!(
        kept.frames().len(),
        whole.len() - begin,
        "nothing is cut yet"
    );
    kept.give_back(given)?;
    right(&kept, &whole)
}

// TEST: RT-I-123
/// The stored history joins its tail also when it begins at a summary, and a gap between the two is still one.
#[test]
fn rt_i_123_a_cut_history_joins_its_tail() -> TestResult {
    let whole = journal(5)?;
    let at = whole.len() - 7;
    let stored = tqa_context::from_summary(&whole[..at]).ok_or("it wasn't cut")?;
    let tail = |from: usize| -> Vec<(Seq, ServerFrame)> {
        let frames = whole[from..].iter();
        frames
            .filter_map(|frame| Some((super::sequence(frame)?, frame.clone())))
            .collect()
    };
    let watermark = Seq::from(at as u64);
    let joined = super::merge_history(stored.clone(), tail(at), watermark)?;
    assert_eq!(joined.len(), stored.len() + 7);
    assert!(super::merge_history(stored.clone(), tail(at + 1), watermark).is_err());
    assert!(super::merge_history(stored[..5].to_vec(), tail(at), watermark).is_err());
    assert!(
        super::merge_history(whole[1..at].to_vec(), Vec::new(), watermark).is_err(),
        "no head, and not from the first"
    );
    Ok(())
}
