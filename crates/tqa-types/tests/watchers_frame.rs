//! PROTO-U-050 (ADR-0042, revision 17): a task wakes itself, and tasks message each other. The runtime journals a
//! watcher's `watcher.started`, its lines or exit as `watcher.woke` (a wake of its task), and its `watcher.ended`; the
//! gateway's turn of a wake or of another task's message carries its `origin` on `user.message` and on `message.user`;
//! the person's Stop watchers reaches the runtime as `watchers.stop`.
use serde_json::{Value, json};
use tqa_types::{
    ClientFrame, Event, PROTOCOL_REVISIONS, ServerFrame, TurnOrigin, WatcherEndReason, WatcherExit,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const TASK: &str = "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6c";

fn round_trip_server(wire: &Value) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
    assert_eq!(&serde_json::to_value(&frame)?, wire, "written back as read");
    Ok(frame)
}

// TEST: PROTO-U-050
#[test]
fn proto_u_050_a_watcher_wake_carries_its_lines_and_its_exit() -> TestResult {
    let lines = json!({"type":"watcher.woke","watcher":"w1","lines":["New chat message: is the shop open?"],"left_out":2});
    let Event::WatcherWoke {
        watcher,
        lines: printed,
        left_out,
        exit,
    } = serde_json::from_value(lines.clone())?
    else {
        return Err("not a watcher.woke".into());
    };
    assert_eq!(
        (watcher.as_str(), printed.as_slice(), left_out, exit),
        (
            "w1",
            ["New chat message: is the shop open?".to_owned()].as_slice(),
            2,
            None
        )
    );
    let exited = json!({"type":"watcher.woke","watcher":"w2","lines":[],"left_out":0,
        "exit":{"status":"exit status: 3","last":["curl: (7) Failed to connect"]}});
    let event: Event = serde_json::from_value(exited.clone())?;
    assert_eq!(
        serde_json::to_value(&event)?,
        exited,
        "written back as read"
    );
    let Event::WatcherWoke { exit, .. } = event else {
        return Err("not a watcher.woke".into());
    };
    assert_eq!(
        exit,
        Some(WatcherExit {
            status: "exit status: 3".into(),
            last: vec!["curl: (7) Failed to connect".into()],
        })
    );
    // Journaled like any event; the retired runtime-to-gateway frame is no frame at all.
    let frame = json!({"type":"event","seq":5,"run_id":null,"step":null,"ts":"2026-12-13T00:00:00Z","event":lines});
    assert!(matches!(
        ServerFrame::parse(frame.to_string().as_bytes())?,
        ServerFrame::Event {
            event: Event::WatcherWoke { .. },
            ..
        }
    ));
    assert!(ServerFrame::parse(br#"{"type":"task.wake","watcher":"w1","lines":[]}"#).is_err());
    Ok(())
}

// TEST: PROTO-U-050
#[test]
fn proto_u_050_a_watcher_s_start_and_end_are_journaled() -> TestResult {
    let started: Event = serde_json::from_value(
        json!({"type":"watcher.started","watcher":"w1","command":"python3 watch_chat.py"}),
    )?;
    assert_eq!(
        started,
        Event::WatcherStarted {
            watcher: "w1".into(),
            command: "python3 watch_chat.py".into(),
        }
    );
    for (reason, wire) in [
        (WatcherEndReason::Exited, "exited"),
        (WatcherEndReason::StoppedByAgent, "stopped_by_agent"),
        (WatcherEndReason::StoppedByPerson, "stopped_by_person"),
        (WatcherEndReason::SandboxEnded, "sandbox_ended"),
    ] {
        let status = (reason == WatcherEndReason::Exited).then(|| "exit status: 3".to_owned());
        let event = Event::WatcherEnded {
            watcher: "w1".into(),
            reason,
            status: status.clone(),
        };
        let mut expected = json!({"type":"watcher.ended","watcher":"w1","reason":wire});
        if let Some(status) = status {
            expected["status"] = json!(status);
        }
        assert_eq!(serde_json::to_value(&event)?, expected);
        assert_eq!(serde_json::from_value::<Event>(expected)?, event);
    }
    Ok(())
}

// TEST: PROTO-U-050
#[test]
fn proto_u_050_a_turn_no_person_typed_names_its_origin() -> TestResult {
    let watcher = json!({"kind":"watcher","watcher":"w1"});
    let task = json!({"kind":"task","task":TASK,"title":"Sales","hop":1});
    for (wire, origin) in [
        (
            watcher,
            TurnOrigin::Watcher {
                watcher: "w1".into(),
            },
        ),
        (
            task,
            TurnOrigin::Task {
                task: TASK.parse()?,
                title: "Sales".into(),
                hop: 1,
            },
        ),
    ] {
        let message = json!({"type":"user.message","text":"framed by the gateway","attachments":[],"origin":wire});
        let frame = ClientFrame::parse(message.to_string().as_bytes())?;
        let ClientFrame::UserMessage { origin: read, .. } = &frame else {
            return Err("not a user.message".into());
        };
        assert_eq!(read.as_deref(), Some(&origin));
        assert_eq!(serde_json::to_value(&frame)?["origin"], wire);
        let journaled: Event = serde_json::from_value(
            json!({"type":"message.user","text":"framed by the gateway","attachments":[],"origin":wire}),
        )?;
        let Event::MessageUser { origin: kept, .. } = &journaled else {
            return Err("not a message.user".into());
        };
        assert_eq!(kept.as_deref(), Some(&origin));
    }
    let person = ClientFrame::parse(br#"{"type":"user.message","text":"hello","attachments":[]}"#)?;
    let ClientFrame::UserMessage { origin, .. } = &person else {
        return Err("not a user.message".into());
    };
    assert_eq!(*origin, None, "a person's message has none");
    assert!(serde_json::to_value(&person)?.get("origin").is_none());
    Ok(())
}

// TEST: PROTO-U-050
#[test]
fn proto_u_050_the_person_s_stop_reaches_the_runtime() -> TestResult {
    let frame = ClientFrame::parse(br#"{"type":"watchers.stop"}"#)?;
    assert_eq!(frame, ClientFrame::WatchersStop {});
    assert_eq!(
        serde_json::to_value(&frame)?,
        json!({"type":"watchers.stop"})
    );
    Ok(())
}

// TEST: PROTO-U-050
#[test]
fn proto_u_050_revision_17_names_them_and_the_floor_stays_10() {
    assert_eq!(tqa_types::PROTOCOL_REVISION, 17);
    assert_eq!(tqa_types::MIN_RUNTIME_REVISION, 10);
    assert_eq!(
        tqa_types::WATCHERS_REVISION,
        17,
        "below it, a runtime gets neither origin nor watchers.stop"
    );
    let row = &PROTOCOL_REVISIONS[16];
    assert_eq!(row.number, 17);
    for named in [
        ("Event", "watcher.woke"),
        ("Event", "left_out"),
        ("WatcherExit", "status"),
        ("WatcherExit", "last"),
        ("Event", "watcher.started"),
        ("Event", "watcher.ended"),
        ("WatcherEndReason", "exited"),
        ("WatcherEndReason", "stopped_by_agent"),
        ("WatcherEndReason", "stopped_by_person"),
        ("WatcherEndReason", "sandbox_ended"),
        ("ClientFrame", "origin"),
        ("Event", "origin"),
        ("TurnOrigin", "watcher"),
        ("TurnOrigin", "task"),
        ("ClientFrame", "watchers.stop"),
    ] {
        assert!(row.schema.contains(&named), "{named:?} in revision 17");
    }
}
