//! PROTO-U-057 (revision 19): why a task's environment didn't start (`cause` on `error`), and why a run was ended from
//! outside (`cause` on `run.cancelled`). Both are closed lists: a word, never the engine's own text, a name or a path. The
//! gateway writes them; no runtime does.
use serde_json::{Value, json};
use tqa_types::{Event, PROTOCOL_REVISIONS, ServerFrame, protocol_schema};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const START: [&str; 10] = [
    "engine",
    "host",
    "image",
    "setting",
    "slow",
    "environment",
    "network",
    "agent_settings",
    "no_answer",
    "too_old",
];
const END: [&str; 2] = ["account_off", "workspace_access"];

fn error(cause: Option<Value>) -> Value {
    let mut frame =
        json!({"type":"error","seq":null,"code":"sandbox_failed","message":"m","retryable":true});
    if let Some(cause) = cause {
        frame["cause"] = cause;
    }
    frame
}

fn cancelled(cause: Option<Value>) -> Value {
    let mut event = json!({"type":"run.cancelled","run_id":"r-1"});
    if let Some(cause) = cause {
        event["cause"] = cause;
    }
    event
}

fn schema_accepts(definition: &str, value: &Value) -> Result<bool, Box<dyn std::error::Error>> {
    let mut schema = protocol_schema();
    schema["$ref"] = json!(format!("#/definitions/{definition}"));
    Ok(jsonschema::validator_for(&schema)?.is_valid(value))
}

// TEST: PROTO-U-057
#[test]
fn proto_u_057_each_word_reads_back_as_sent_and_absent_stays_absent() -> TestResult {
    for cause in START
        .map(|word| Some(json!(word)))
        .into_iter()
        .chain([None])
    {
        let wire = error(cause);
        let frame = ServerFrame::parse(&serde_json::to_vec(&wire)?)?;
        assert_eq!(serde_json::to_value(&frame)?, wire);
        assert!(schema_accepts("ServerFrame", &wire)?, "{wire}");
    }
    for cause in END.map(|word| Some(json!(word))).into_iter().chain([None]) {
        let wire = cancelled(cause);
        let event: Event = serde_json::from_value(wire.clone())?;
        assert_eq!(serde_json::to_value(&event)?, wire);
        assert!(schema_accepts("Event", &wire)?, "{wire}");
    }
    Ok(())
}

// TEST: PROTO-U-057
#[test]
fn proto_u_057_any_other_word_is_refused_and_neither_list_takes_the_others() -> TestResult {
    for wrong in [
        json!("docker: no space left on /var/lib"),
        json!("Engine"),
        json!(""),
        json!(3),
        json!(END[0]),
    ] {
        let wire = error(Some(wrong));
        assert!(
            ServerFrame::parse(&serde_json::to_vec(&wire)?).is_err(),
            "{wire}"
        );
    }
    for wrong in [json!("person"), json!(START[0])] {
        let wire = cancelled(Some(wrong));
        assert!(
            serde_json::from_value::<Event>(wire.clone()).is_err(),
            "{wire}"
        );
    }
    let row = PROTOCOL_REVISIONS
        .iter()
        .find(|revision| revision.number == 19)
        .ok_or("no row for revision 19")?;
    for name in [
        ("ServerFrame", "cause"),
        ("Event", "cause"),
        ("StartCause", "engine"),
        ("EndCause", "account_off"),
    ] {
        assert!(row.schema.contains(&name), "{name:?}");
    }
    Ok(())
}
