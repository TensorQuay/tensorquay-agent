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
