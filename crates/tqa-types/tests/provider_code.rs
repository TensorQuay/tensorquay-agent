//! PROTO-U-056 (revision 19): the provider's own error code on `run.failed` and `provider.retry`. A provider may put anything
//! there, the key it was sent included, and a key can be a short plain token too: so a code is lower-case letters and
//! underscores, at most 48, or a number of at most six digits. The parser and the exported schema agree.
use serde_json::{Value, json};
use tqa_types::{Event, PROTOCOL_REVISIONS, ServerFrame, protocol_schema};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn both(code: Option<&Value>) -> [Value; 2] {
    [
        json!({"type":"run.failed","run_id":"r-1","reason":"http 400","code":"provider_error"}),
        json!({"type":"provider.retry","attempt":1,"delay_ms":250,"reason":"http 500"}),
    ]
    .map(|mut event| {
        if let Some(code) = code {
            event["provider_code"] = code.clone();
        }
        event
    })
}

fn parses(event: &Value) -> Result<bool, Box<dyn std::error::Error>> {
    let frame = json!({"type":"event","seq":1,"run_id":"r-1","step":null,"ts":"2000-01-01T00:00:00Z","event":event});
    Ok(ServerFrame::parse(&serde_json::to_vec(&frame)?).is_ok())
}

fn schema_accepts(event: &Value) -> Result<bool, Box<dyn std::error::Error>> {
    let mut schema = protocol_schema();
    schema["$ref"] = json!("#/definitions/Event");
    Ok(jsonschema::validator_for(&schema)?.is_valid(event))
}

// TEST: PROTO-U-056
#[test]
fn proto_u_056_a_code_reads_back_as_sent_and_absent_stays_absent() -> TestResult {
    let long = "a_".repeat(24);
    for code in [
        None,
        Some(json!("context_length_exceeded")),
        Some(json!("insufficient_quota")),
        Some(json!("a")),
        Some(json!(long)),
        Some(json!("7")),
        Some(json!("400")),
        Some(json!("999999")),
    ] {
        for event in both(code.as_ref()) {
            let read: Event = serde_json::from_value(event.clone())?;
            assert_eq!(serde_json::to_value(&read)?, event, "as sent");
            assert!(parses(&event)? && schema_accepts(&event)?, "{event}");
        }
    }
    Ok(())
}

// TEST: PROTO-U-056
#[test]
fn proto_u_056_anything_else_is_refused_by_both() -> TestResult {
    for wrong in [
        json!(""),
        json!(null),
        json!(400),
        json!("a".repeat(49)),
        json!("1234567"),
        json!("Rate_Limit"),
        json!("rate limit"),
        json!("rate-limit"),
        json!("rate.limit"),
        json!("rate_limit\n"),
        json!("error_429"),
        json!("[redacted]"),
        json!("sk-proj-abc"),
        json!("plumtree47garden"),
        json!("größe"),
    ] {
        for event in both(Some(&wrong)) {
            assert!(!parses(&event)?, "taken: {wrong}");
            assert!(!schema_accepts(&event)?, "the schema takes {wrong}");
        }
    }
    Ok(())
}

// TEST: PROTO-U-056
#[test]
fn proto_u_056_it_came_with_revision_19() -> TestResult {
    let row = PROTOCOL_REVISIONS
        .iter()
        .find(|revision| revision.number == 19)
        .ok_or("no row for revision 19")?;
    assert!(row.schema.contains(&("Event", "provider_code")));
    assert!(row.removes.is_empty());
    Ok(())
}
