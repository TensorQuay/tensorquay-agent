//! PROTO-U-055 (revision 19, ADR-0042): the watchers that run now, told outside the journal. A run's events follow one
//! another without a gap, so a watcher's start and end wait for the run's end there; `watchers.now` says them at once.
//! The gateway takes it from a sandbox, so everything in it is bounded: three watchers, an id of the runtime's own form, a
//! command as long as `tqa-watch` takes one.
use serde_json::{Value, json};
use tqa_types::{PROTOCOL_REVISIONS, ServerFrame, protocol_schema};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn watcher(id: &str, command: &str) -> Value {
    json!({"id": id, "command": command, "started_at": "2026-12-25T21:55:00Z"})
}

fn now(watchers: &Value) -> Value {
    json!({"type": "watchers.now", "watchers": watchers})
}

fn schema_accepts(frame: &Value) -> Result<bool, Box<dyn std::error::Error>> {
    let mut schema = protocol_schema();
    schema["$ref"] = json!("#/definitions/ServerFrame");
    Ok(jsonschema::validator_for(&schema)?.is_valid(frame))
}

// TEST: PROTO-U-055
#[test]
fn proto_u_055_the_whole_list_is_told_and_reads_back_as_sent() -> TestResult {
    for watchers in [
        json!([]),
        json!([watcher("w1", "python3 watch_chat.py")]),
        // A command is what somebody wrote, in any script and over several lines: kept as it is.
        json!([
            watcher(
                "w2",
                "while :; do\n\tcurl -s http://localhost/<b>x</b>; sleep 5\ndone"
            ),
            watcher("w3", "tail -f 日志.log"),
            watcher("w12", &"x".repeat(4096)),
        ]),
    ] {
        let wire = now(&watchers);
        let frame = ServerFrame::parse(&serde_json::to_vec(&wire)?)?;
        assert_eq!(serde_json::to_value(&frame)?, wire);
        assert!(schema_accepts(&wire)?, "{wire}");
    }
    Ok(())
}

// TEST: PROTO-U-055
#[test]
fn proto_u_055_a_list_beyond_its_bounds_is_no_frame() -> TestResult {
    let one = watcher("w1", "watch");
    for wrong in [
        json!([
            one,
            watcher("w2", "b"),
            watcher("w3", "c"),
            watcher("w4", "d")
        ]),
        json!([one, one]),
        json!([watcher("", "watch")]),
        json!([watcher("<b>w1</b>", "watch")]),
        json!([watcher("w1234567890", "watch")]),
        json!([watcher("w1", "")]),
        json!([watcher("w1", &"x".repeat(4097))]),
        json!([{"id": "w1", "command": "watch", "started_at": "yesterday"}]),
        json!([{"id": "w1", "command": "watch"}]),
        json!(null),
    ] {
        let error = ServerFrame::parse(&serde_json::to_vec(&now(&wrong))?)
            .err()
            .ok_or_else(|| format!("taken: {wrong}"))?;
        // A known frame that is wrong, never an unknown one (PROTO-U-003).
        assert_eq!(error.code, tqa_types::ErrorCode::InvalidFrame, "{wrong}");
    }
    Ok(())
}

// TEST: PROTO-U-055
#[test]
fn proto_u_055_it_came_with_revision_19() -> TestResult {
    let row = PROTOCOL_REVISIONS
        .iter()
        .find(|revision| revision.number == 19)
        .ok_or("no row for revision 19")?;
    for name in [("ServerFrame", "watchers.now"), ("ServerFrame", "watchers")] {
        assert!(
            row.schema.contains(&name),
            "{name:?} isn't in {:?}",
            row.schema
        );
    }
    assert!(row.removes.is_empty());
    Ok(())
}
