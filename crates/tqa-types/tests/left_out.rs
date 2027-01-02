//! PROTO-U-053 (revision 19): the part of a task that its person left out, on the message that carries the choice to the
//! runtime (`left_out`) and in the journal (`history.left_out`); and what kind of failure ended a run (`run.failed`'s
//! `failure`). Written on the wire's own JSON, as an older or a newer peer sees it.
use serde_json::{Value, json};
use tqa_types::{
    ClientFrame, ErrorCode, Event, MIN_RUNTIME_REVISION, PROTOCOL_REVISION, PROTOCOL_REVISIONS,
    ServerFrame,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// `event` as the journal holds it, read and written back.
fn journaled(event: &Value) -> Result<Value, Box<dyn std::error::Error>> {
    let frame = json!({"type":"event","seq":9,"run_id":null,"step":null,"ts":"2026-12-24T00:00:00Z","event":event});
    let read = ServerFrame::parse(frame.to_string().as_bytes())?;
    Ok(serde_json::to_value(&read)?["event"].take())
}

/// A person's message with `left_out`, read and written back.
fn message(left_out: &Value) -> Result<Value, Box<dyn std::error::Error>> {
    let frame =
        json!({"type":"user.message","text":"Go on, please.","attachments":[],"left_out":left_out});
    let read = ClientFrame::parse(frame.to_string().as_bytes())?;
    Ok(serde_json::to_value(&read)?)
}

/// `count` parts with something between each two.
fn many(count: u64) -> Value {
    (0..count)
        .map(|n| json!({"from": n * 10 + 1, "through": n * 10 + 5}))
        .collect()
}

/// Lists of parts that say nothing a reader could follow: each with what is wrong with it.
fn refused() -> Vec<(&'static str, Value)> {
    vec![
        ("ends before it begins", json!([{"from":7,"through":6}])),
        ("begins before the journal", json!([{"from":0,"through":6}])),
        (
            "two parts overlap",
            json!([{"from":3,"through":9},{"from":9,"through":12}]),
        ),
        (
            "not in the journal's order",
            json!([{"from":20,"through":22},{"from":3,"through":9}]),
        ),
        ("more than 64 parts", many(65)),
        ("no end", json!([{"from":3}])),
        ("not a list", json!({"from":3,"through":9})),
    ]
}

// TEST: PROTO-U-053
#[test]
fn proto_u_053_the_choice_is_an_event_that_lists_every_part() -> TestResult {
    for parts in [
        json!([{"from":3,"through":9}]),
        json!([{"from":3,"through":9},{"from":20,"through":31}]),
        json!([{"from":4,"through":4}]),
        many(64),
        // Brought back: nothing is left out any more.
        json!([]),
    ] {
        let event = json!({"type":"history.left_out","parts":parts});
        assert_eq!(journaled(&event)?, event, "written back as read");
    }
    for (why, parts) in refused() {
        let event = json!({"type":"history.left_out","parts":parts});
        assert!(journaled(&event).is_err(), "accepted: {why}");
    }
    assert!(
        journaled(&json!({"type":"history.left_out"})).is_err(),
        "an event that doesn't say what is left out"
    );
    Ok(())
}

// TEST: PROTO-U-053
#[test]
fn proto_u_053_a_message_carries_the_choice_and_an_unchanged_one_is_not_written() -> TestResult {
    let parts = json!([{"from":3,"through":9}]);
    assert_eq!(message(&parts)?["left_out"], parts);
    // Brought back is not the same as unchanged: the empty list has to reach the runtime.
    assert_eq!(message(&json!([]))?["left_out"], json!([]));
    for (why, parts) in refused() {
        assert!(message(&parts).is_err(), "accepted: {why}");
    }
    let plain =
        ClientFrame::parse(br#"{"type":"user.message","text":"Go on, please.","attachments":[]}"#)?;
    let plain = serde_json::to_value(&plain)?;
    assert!(
        plain.get("left_out").is_none(),
        "an ordinary message reads as before for every older runtime: {plain}"
    );
    Ok(())
}

// TEST: PROTO-U-053
#[test]
fn proto_u_053_a_failed_run_says_what_kind_of_failure_it_is() -> TestResult {
    let failed = |more: Value| {
        let mut event =
            json!({"type":"run.failed","run_id":"r-3","reason":"http 400","code":"provider_error"});
        if let (Some(event), Some(more)) = (event.as_object_mut(), more.as_object()) {
            event.extend(more.clone());
        }
        event
    };
    for word in ["refused", "action_needed", "passing"] {
        let event = failed(json!({"failure": word}));
        assert_eq!(journaled(&event)?, event, "written back as read");
    }
    assert!(journaled(&failed(json!({"failure": "maybe"}))).is_err());
    // A history written before it says nothing, and is read and written as it was.
    let before = failed(json!({}));
    assert_eq!(journaled(&before)?, before);
    let Event::RunFailed { code, .. } = serde_json::from_value(before)? else {
        return Err("not a run.failed".into());
    };
    assert_eq!(code, ErrorCode::ProviderError);
    Ok(())
}

// TEST: PROTO-U-053
/// A run that can't read what was left out says so by a code of its own, so that the page can offer to bring it back.
#[test]
fn proto_u_053_a_choice_that_cannot_be_read_has_its_own_code() -> TestResult {
    let event = json!({"type":"run.failed","run_id":"r-3","code":"left_out_unreadable",
        "reason":"What was left out of this task can't be read.","failure":"action_needed"});
    assert_eq!(journaled(&event)?, event);
    let code: ErrorCode = serde_json::from_value(event["code"].clone())?;
    assert_eq!(code.as_str(), "left_out_unreadable");
    assert!(!code.retryable(), "the same journal is refused again");
    // A gateway below revision 19 can't read the code: the runtime tells it `internal` instead (RT-I-102).
    assert_eq!(tqa_types::LEFT_OUT_REVISION, 19);
    Ok(())
}

// TEST: PROTO-U-053
#[test]
fn proto_u_053_both_came_with_revision_18_and_the_floor_stays() -> TestResult {
    assert_eq!(PROTOCOL_REVISION, 19);
    // A runtime below it gets no choice: its sandbox is replaced, or the message refused (GW-I-582).
    assert_eq!(MIN_RUNTIME_REVISION, 10);
    let row = PROTOCOL_REVISIONS
        .iter()
        .find(|revision| revision.number == 19)
        .ok_or("no row for revision 19")?;
    for name in [
        ("Event", "history.left_out"),
        ("Event", "parts"),
        ("ClientFrame", "left_out"),
        ("LeftOutPart", "from"),
        ("LeftOutPart", "through"),
        ("Event", "failure"),
        ("RunFailure", "refused"),
        ("RunFailure", "action_needed"),
        ("RunFailure", "passing"),
        ("ErrorCode", "left_out_unreadable"),
    ] {
        assert!(
            row.schema.contains(&name),
            "{name:?} isn't in {:?}",
            row.schema
        );
    }
    assert!(row.removes.is_empty());
    Ok(())
}

// TEST: PROTO-U-053
/// The gateway's word to the task's open pages: the whole list as it stands now. It is no event, so it has no sequence.
#[test]
fn proto_u_053_the_open_pages_are_told_the_whole_list() -> TestResult {
    for parts in [
        json!([]),
        json!([{"from": 4, "through": 9}]),
        json!([{"from": 4, "through": 9}, {"from": 13, "through": 15}]),
    ] {
        let wire = json!({"type":"history.left_out.changed","left_out":parts});
        let frame = tqa_types::ServerFrame::parse(&serde_json::to_vec(&wire)?)?;
        assert_eq!(serde_json::to_value(&frame)?, wire);
    }
    for wrong in [
        json!([{"from": 9, "through": 4}]),
        json!([{"from": 4, "through": 9}, {"from": 9, "through": 12}]),
        json!(null),
    ] {
        let wire = json!({"type":"history.left_out.changed","left_out":wrong});
        assert!(
            tqa_types::ServerFrame::parse(&serde_json::to_vec(&wire)?).is_err(),
            "{wrong}"
        );
    }
    let without = json!({"type":"history.left_out.changed"});
    assert!(tqa_types::ServerFrame::parse(&serde_json::to_vec(&without)?).is_err());
    Ok(())
}
