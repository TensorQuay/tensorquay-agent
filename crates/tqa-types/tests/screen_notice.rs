//! PROTO-U-038: `screen.notice` is the gateway's browser-only screen notice (ADR-0039's contract): what happened, who,
//! when and the event it came after; a hand-back also says how long and how it ended. It round-trips exactly, carries
//! no sequence, and is refused malformed, naming why.
use serde_json::{Value, json};
use tqa_types::{ErrorCode, ScreenEnded, ScreenNoticeKind, ScreenPerson, ServerFrame};

const PERSON: &str = "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6c";

fn notice(kind: &str) -> Value {
    json!({"type": "screen.notice", "kind": kind, "by": {"id": PERSON, "name": "Ada"},
        "at": "2026-10-05T12:00:00Z", "after_seq": 41})
}

// TEST: PROTO-U-038
#[test]
fn proto_u_038_a_screen_notice_round_trips_without_a_sequence()
-> Result<(), Box<dyn std::error::Error>> {
    let mut wire = notice("screen.handed_back");
    wire["seconds"] = json!(95);
    wire["ended"] = json!("socket_closed");
    let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
    assert_eq!(
        frame,
        ServerFrame::ScreenNotice {
            kind: ScreenNoticeKind::HandedBack,
            by: Some(ScreenPerson {
                id: PERSON.to_owned(),
                name: "Ada".to_owned()
            }),
            at: "2026-10-05T12:00:00Z".to_owned(),
            after_seq: 41,
            seconds: Some(95),
            ended: Some(ScreenEnded::SocketClosed),
            why: None,
            reason: None,
        }
    );
    assert_eq!(
        serde_json::to_value(&frame)?,
        wire,
        "exactly the wire shape: no seq"
    );
    for kind in ["screen.taken_over", "screen.signed_out"] {
        let wire = notice(kind);
        let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
        assert_eq!(serde_json::to_value(&frame)?, wire, "{kind}");
    }
    // Handed back by a restart: no length.
    let mut wire = notice("screen.handed_back");
    wire["ended"] = json!("restart");
    let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
    assert_eq!(serde_json::to_value(&frame)?, wire);
    Ok(())
}

// TEST: PROTO-U-038
#[test]
fn proto_u_038_a_malformed_screen_notice_is_refused() {
    let with = |kind: &str, change: &dyn Fn(&mut Value)| {
        let mut wire = notice(kind);
        change(&mut wire);
        wire
    };
    let hand_back = |wire: &mut Value| {
        wire["seconds"] = json!(95);
        wire["ended"] = json!("hand_back");
    };
    for wire in [
        with("screen.typed", &|_| {}),
        with("screen.taken_over", &|wire| {
            wire["by"]["id"] = json!("not-a-uuid");
        }),
        with("screen.taken_over", &|wire| wire["by"]["name"] = json!("")),
        with("screen.taken_over", &|wire| {
            wire["by"]["name"] = json!("Ada\nLovelace");
        }),
        with("screen.taken_over", &|wire| {
            wire["by"]["name"] = json!("x".repeat(255));
        }),
        with("screen.taken_over", &|wire| wire["at"] = json!("yesterday")),
        with("screen.taken_over", &|wire| wire["after_seq"] = json!(-1)),
        with("screen.taken_over", &|wire| {
            wire["by"]["typed"] = json!("secret");
        }),
        // A hand-back without how long or how it ended, and either on another kind.
        with("screen.handed_back", &|_| {}),
        with("screen.handed_back", &|wire| wire["seconds"] = json!(95)),
        with("screen.taken_over", &hand_back),
        with("screen.signed_out", &|wire| {
            wire["ended"] = json!("hand_back");
        }),
        with("screen.handed_back", &|wire| {
            hand_back(wire);
            wire["ended"] = json!("timeout");
        }),
        // A restart's hand-back has no length; any other has one.
        with("screen.handed_back", &|wire| {
            hand_back(wire);
            wire["ended"] = json!("restart");
        }),
        with("screen.handed_back", &|wire| {
            wire["ended"] = json!("socket_closed");
        }),
    ] {
        let refused = ServerFrame::parse(wire.to_string().as_bytes());
        assert!(
            matches!(&refused, Err(error) if error.code == ErrorCode::InvalidFrame),
            "{wire}: {refused:?}"
        );
    }
}

// TEST: PROTO-U-039
#[test]
fn proto_u_039_a_failed_sign_out_says_why_and_only_it_does()
-> Result<(), Box<dyn std::error::Error>> {
    for reason in ["not_cleared", "unconfirmed"] {
        let mut wire = notice("screen.sign_out_failed");
        wire["reason"] = json!(reason);
        let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
        assert_eq!(serde_json::to_value(&frame)?, wire, "{reason}");
    }
    let refused = |wire: Value| matches!(ServerFrame::parse(wire.to_string().as_bytes()), Err(error) if error.code == ErrorCode::InvalidFrame);
    assert!(
        refused(notice("screen.sign_out_failed")),
        "a failure without its reason"
    );
    let mut signed_out = notice("screen.signed_out");
    signed_out["reason"] = json!("unconfirmed");
    assert!(refused(signed_out), "a reason on another kind");
    let mut unknown = notice("screen.sign_out_failed");
    unknown["reason"] = json!("timeout");
    assert!(refused(unknown), "a reason outside the list");
    Ok(())
}

// TEST: PROTO-U-039
#[test]
fn proto_u_039_the_runtime_answers_a_sign_out_with_ok_or_a_reason()
-> Result<(), Box<dyn std::error::Error>> {
    use tqa_types::{ClientFrame, SignOutFailure};
    let ask = ClientFrame::parse(json!({"type": "screen.sign_out"}).to_string().as_bytes())?;
    assert_eq!(ask, ClientFrame::ScreenSignOut {});
    assert_eq!(
        serde_json::to_value(&ask)?,
        json!({"type": "screen.sign_out"})
    );
    let done = ServerFrame::parse(
        json!({"type": "screen.sign_out.done", "ok": true})
            .to_string()
            .as_bytes(),
    )?;
    assert_eq!(
        done,
        ServerFrame::ScreenSignOutDone {
            ok: true,
            reason: None,
            ready: true
        }
    );
    for (wire, reason) in [
        ("profile_in_use", SignOutFailure::ProfileInUse),
        ("io_error", SignOutFailure::IoError),
    ] {
        let frame = ServerFrame::parse(
            json!({"type": "screen.sign_out.done", "ok": false, "reason": wire})
                .to_string()
                .as_bytes(),
        )?;
        assert_eq!(
            frame,
            ServerFrame::ScreenSignOutDone {
                ok: false,
                reason: Some(reason),
                ready: true
            }
        );
    }
    for wire in [
        json!({"type": "screen.sign_out.done", "ok": false}),
        json!({"type": "screen.sign_out.done", "ok": true, "reason": "io_error"}),
        json!({"type": "screen.sign_out.done", "ok": false, "reason": "disk_full"}),
        json!({"type": "screen.sign_out.done"}),
    ] {
        assert!(
            matches!(ServerFrame::parse(wire.to_string().as_bytes()), Err(error) if error.code == ErrorCode::InvalidFrame),
            "{wire}"
        );
    }
    Ok(())
}

// TEST: PROTO-U-041
#[test]
fn proto_u_041_the_runtime_says_when_a_run_end_reset_is_over()
-> Result<(), Box<dyn std::error::Error>> {
    for ok in [true, false] {
        let wire = json!({"type": "screen.reset", "ok": ok});
        let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
        assert_eq!(
            frame,
            ServerFrame::ScreenReset {
                ok,
                ready: true,
                kept: false
            }
        );
        assert_eq!(serde_json::to_value(&frame)?, wire);
    }
    // The browser didn't come back in time (16r's sec_059_a): said, and carried both ways.
    let wire = json!({"type": "screen.reset", "ok": true, "ready": false});
    let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
    assert_eq!(
        frame,
        ServerFrame::ScreenReset {
            ok: true,
            ready: false,
            kept: false
        }
    );
    assert_eq!(serde_json::to_value(&frame)?, wire);
    for bad in [
        json!({"type": "screen.reset"}),
        json!({"type": "screen.reset", "ok": "yes"}),
    ] {
        assert!(
            ServerFrame::parse(bad.to_string().as_bytes()).is_err(),
            "{bad}"
        );
    }
    Ok(())
}

// TEST: PROTO-U-047
// An administrator's stop of a task's sandbox is told to the task's owner without naming the administrator: the
// notice carries no `by` (the audit row says who). Every other kind still names its person.
#[test]
fn proto_u_047_an_administrators_stop_names_nobody() -> Result<(), Box<dyn std::error::Error>> {
    let mut wire = notice("sandbox.stopped");
    wire.as_object_mut().ok_or("object")?.remove("by");
    let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
    assert_eq!(serde_json::to_value(&frame)?, wire, "no by on the wire");
    // Naming the administrator is refused.
    let named = notice("sandbox.stopped");
    let error = ServerFrame::parse(named.to_string().as_bytes())
        .err()
        .ok_or("a named stop parsed")?;
    assert_eq!(error.code, ErrorCode::InvalidFrame);
    // Every other kind still names its person.
    for kind in [
        "screen.taken_over",
        "screen.signed_out",
        "screen.sign_in_kept",
    ] {
        let mut wire = notice(kind);
        wire.as_object_mut().ok_or("object")?.remove("by");
        assert!(
            ServerFrame::parse(wire.to_string().as_bytes()).is_err(),
            "{kind} without by"
        );
    }
    Ok(())
}

// TEST: PROTO-U-052
// A hand-back names what ended it (ADR-0039 section 6, amended 19 Dec 2026): each `ended` round-trips exactly, and a
// sandbox's end says why, from a closed list. `socket_closed` still parses: rows stored before 18.6.0 carry it.
#[test]
fn proto_u_052_a_hand_back_names_its_cause() -> Result<(), Box<dyn std::error::Error>> {
    use tqa_types::ScreenEndedWhy;
    for (wire_ended, ended) in [
        ("hand_back", ScreenEnded::HandBack),
        ("page_closed", ScreenEnded::PageClosed),
        ("access_changed", ScreenEnded::AccessChanged),
        ("bridge_lost", ScreenEnded::BridgeLost),
        ("socket_closed", ScreenEnded::SocketClosed),
    ] {
        let mut wire = notice("screen.handed_back");
        wire["seconds"] = json!(95);
        wire["ended"] = json!(wire_ended);
        let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
        assert!(
            matches!(&frame, ServerFrame::ScreenNotice { ended: Some(found), why: None, .. } if *found == ended),
            "{wire_ended}: {frame:?}"
        );
        assert_eq!(serde_json::to_value(&frame)?, wire, "{wire_ended}");
    }
    for (wire_why, why) in [
        ("lost", ScreenEndedWhy::Lost),
        ("environment_changed", ScreenEndedWhy::EnvironmentChanged),
        ("other", ScreenEndedWhy::Other),
    ] {
        let mut wire = notice("screen.handed_back");
        wire["seconds"] = json!(95);
        wire["ended"] = json!("sandbox_ended");
        wire["why"] = json!(wire_why);
        let frame = ServerFrame::parse(wire.to_string().as_bytes())?;
        assert!(
            matches!(
                &frame,
                ServerFrame::ScreenNotice { ended: Some(ScreenEnded::SandboxEnded), why: Some(found), .. }
                    if *found == why
            ),
            "{wire_why}: {frame:?}"
        );
        assert_eq!(serde_json::to_value(&frame)?, wire, "{wire_why}");
    }
    // A restart's still has no length and no why.
    let mut wire = notice("screen.handed_back");
    wire["ended"] = json!("restart");
    assert_eq!(
        serde_json::to_value(ServerFrame::parse(wire.to_string().as_bytes())?)?,
        wire
    );
    Ok(())
}

// TEST: PROTO-U-052
#[test]
fn proto_u_052_a_why_comes_with_a_sandbox_s_end_only() {
    let hand_back = |ended: &str, why: Option<&str>| {
        let mut wire = notice("screen.handed_back");
        wire["seconds"] = json!(95);
        wire["ended"] = json!(ended);
        if let Some(why) = why {
            wire["why"] = json!(why);
        }
        wire
    };
    let mut on_another_kind = notice("screen.taken_over");
    on_another_kind["why"] = json!("lost");
    for wire in [
        // A why without a sandbox's end.
        hand_back("hand_back", Some("lost")),
        hand_back("page_closed", Some("other")),
        hand_back("access_changed", Some("lost")),
        hand_back("bridge_lost", Some("lost")),
        hand_back("socket_closed", Some("lost")),
        // On another kind.
        on_another_kind,
        // A sandbox's end without its why, and an unknown one.
        hand_back("sandbox_ended", None),
        hand_back("sandbox_ended", Some("idle")),
        hand_back("sandbox_ended", Some("")),
        // An unknown cause.
        hand_back("timeout", None),
    ] {
        let refused = ServerFrame::parse(wire.to_string().as_bytes());
        assert!(
            matches!(&refused, Err(error) if error.code == ErrorCode::InvalidFrame),
            "{wire}: {refused:?}"
        );
    }
}

// TEST: PROTO-U-052
// The protocol schema (`tqa-protocol-v1.json`, which the web's validators are generated from) lists the closed why values and the new causes.
#[test]
fn proto_u_052_the_schema_lists_the_causes_and_whys() -> Result<(), Box<dyn std::error::Error>> {
    let schema = serde_json::to_string(&tqa_types::protocol_schema())?;
    for value in [
        "page_closed",
        "sandbox_ended",
        "access_changed",
        "bridge_lost",
        "socket_closed",
        "environment_changed",
    ] {
        assert!(
            schema.contains(&format!("\"{value}\"")),
            "{value} missing from the schema"
        );
    }
    Ok(())
}
