//! PROTO-U-058: what stands before a task's last summary, as the gateway keeps it and gives it to the task's runtime. No frame can
//! hold it.
use serde_json::json;
use tqa_types::{
    Event, HISTORY_HEAD_FORM, HistoryHead, LeftOutPart, Opening, Seq, ServerFrame, protocol_schema,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn head() -> Result<HistoryHead, Box<dyn std::error::Error>> {
    let first = json!({"type": "event", "seq": 1, "run_id": null, "step": null, "ts": "2026-12-27T00:00:00Z",
        "event": {"type": "message.user", "text": "begin \u{0} here", "attachments": []}});
    let part = LeftOutPart {
        from: Seq::from(12),
        through: Seq::from(30),
    };
    Ok(HistoryHead {
        begin: Seq::from(40),
        summary: Seq::from(44),
        summarised_before: Some(Seq::from(9)),
        first_message: Some(ServerFrame::parse(&serde_json::to_vec(&first)?)?),
        first_message_filed: true,
        opening: vec![
            Opening::FirstMessage,
            Opening::Line("went back".into()),
            Opening::Summary,
        ],
        left_out: vec![part],
        chosen: Some((Seq::from(31), vec![part])),
        ends: vec![(Seq::from(20), Seq::from(30))],
        environment: None,
        set_up: None,
        notes: Some("notes".into()),
        counts: Vec::new(),
    })
}

// TEST: PROTO-U-058
/// It comes back as it went, a zero byte in a person's words too; a field that this form doesn't have is refused.
#[test]
fn proto_u_058_a_head_comes_back_as_it_was() -> TestResult {
    let head = head()?;
    let mut value = serde_json::to_value(&head)?;
    assert_eq!(serde_json::from_value::<HistoryHead>(value.clone())?, head);
    value["later"] = json!(1);
    assert!(serde_json::from_value::<HistoryHead>(value).is_err());
    Ok(())
}

// TEST: PROTO-U-058
/// The form's number belongs to exactly these fields: whoever changes them changes it, so that no version takes an older head for a
/// complete one.
#[test]
fn proto_u_058_the_form_goes_up_with_its_fields() -> TestResult {
    let value = serde_json::to_value(head()?)?;
    let fields: Vec<&String> = value.as_object().ok_or("no object")?.keys().collect();
    let mut known = [
        "begin",
        "summary",
        "summarised_before",
        "first_message",
        "first_message_filed",
        "opening",
        "left_out",
        "chosen",
        "ends",
        "environment",
        "set_up",
        "notes",
        "counts",
    ];
    known.sort_unstable();
    let mut fields: Vec<&str> = fields.into_iter().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!((HISTORY_HEAD_FORM, fields), (1, known.to_vec()));
    Ok(())
}

// TEST: PROTO-U-058
/// Neither side can send one in a frame, and the protocol doesn't name one.
#[test]
fn proto_u_058_no_frame_holds_a_head() -> TestResult {
    let frame = ServerFrame::Event {
        seq: Seq::from(39),
        run_id: None,
        step: None,
        ts: "2026-12-27T00:00:00Z".into(),
        event: Event::HistoryHead(Box::new(head()?)),
    };
    assert!(serde_json::to_vec(&frame).is_err());
    for kind in ["history_head", "HistoryHead", "history.head"] {
        let frame = json!({"type": "event", "seq": 39, "run_id": null, "step": null, "ts": "2026-12-27T00:00:00Z",
            "event": {"type": kind}});
        assert!(
            ServerFrame::parse(&serde_json::to_vec(&frame)?).is_err(),
            "{kind}"
        );
    }
    assert!(!protocol_schema().to_string().contains("summarised_before"));
    Ok(())
}
