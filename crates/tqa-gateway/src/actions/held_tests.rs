//! GW-U-078: the messages held behind a run become one user turn: in order, within one turn's bounds.
use super::{Part, join};
use tqa_types::{ClientFrame, MAX_ATTACHMENTS, MAX_USER_MESSAGE_BYTES};

fn part(text: &str, attachments: &[&str]) -> Part {
    Part {
        text: text.to_owned(),
        attachments: attachments.iter().map(|a| (*a).to_owned()).collect(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
    }
}

// TEST: GW-U-078
#[test]
fn gw_u_078_held_messages_join_in_order_with_a_blank_line_and_each_attachment_once() {
    let (taken, turn) = join(&[
        part("also check the tests", &["uploads/a.png"]),
        part(
            "and update the changelog",
            &["uploads/b.log", "uploads/a.png"],
        ),
    ]);
    assert_eq!(taken, 2);
    assert_eq!(
        turn,
        ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: "also check the tests\n\nand update the changelog".into(),
            attachments: vec!["uploads/a.png".into(), "uploads/b.log".into()],
            host_keys: Vec::new(),
            left_out: None,
        }
    );
    // One message is sent as it was written.
    let (taken, turn) = join(&[part("only this", &[])]);
    assert_eq!(taken, 1);
    assert_eq!(
        turn,
        ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: "only this".into(),
            attachments: vec![],
            host_keys: Vec::new(),
            left_out: None,
        }
    );
}

// TEST: GW-U-078
#[test]
fn gw_u_078_a_turn_stops_where_the_next_message_would_not_fit()
-> Result<(), Box<dyn std::error::Error>> {
    // Text: two messages that each fit but not together (with the separator) make two turns.
    let half = "x".repeat(MAX_USER_MESSAGE_BYTES / 2);
    let (taken, _) = join(&[part(&half, &[]), part(&half, &[]), part("third", &[])]);
    assert_eq!(taken, 1, "the second would pass the bound by the separator");
    // Attachments: at most the protocol's number, counted once each.
    let many: Vec<String> = (0..MAX_ATTACHMENTS)
        .map(|i| format!("uploads/{i}"))
        .collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let (taken, turn) = join(&[
        part("all of them", &refs),
        part("the same again", &refs),
        part("one more", &["uploads/extra"]),
    ]);
    assert_eq!(
        taken, 2,
        "repeated attachments count once; a new one doesn't fit"
    );
    let ClientFrame::UserMessage { attachments, .. } = turn else {
        return Err("a user turn".into());
    };
    assert_eq!(attachments.len(), MAX_ATTACHMENTS);
    // Each turn is a valid frame on the wire.
    let (_, turn) = join(&[part(&half, &[]), part(&half[1..], &[])]);
    assert!(ClientFrame::parse(&serde_json::to_vec(&turn)?).is_ok());
    Ok(())
}

// TEST: GW-U-145
#[test]
fn gw_u_145_a_wake_is_a_turn_of_its_own_with_its_marker() {
    let wake = tqa_types::TeamWake { after: 4 };
    let woken = Part {
        team_wake: Some(wake),
        channel_wake: None,
        origin: None,
        ..part("New messages from your lead since message 4.", &[])
    };
    // The wake goes alone, marked, even with a person's message waiting behind it: joined, the person's words would
    // show as the gateway's notice, or the notice as the person's words.
    let (taken, turn) = join(&[woken.clone(), part("a person's message", &[])]);
    assert_eq!(taken, 1);
    assert_eq!(
        turn,
        ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: Some(wake),
            channel_wake: None,
            origin: None,
            text: "New messages from your lead since message 4.".into(),
            attachments: Vec::new(),
            host_keys: Vec::new(),
            left_out: None,
        }
    );
    // A person's message ahead of it goes without it; the wake waits for its own turn.
    let (taken, turn) = join(&[part("earlier", &[]), woken]);
    assert_eq!(taken, 1);
    assert!(matches!(
        turn,
        ClientFrame::UserMessage {
            team_wake: None,
            channel_wake: None,
            origin: None,
            ..
        }
    ));
}

// TEST: GW-U-078
#[test]
fn gw_u_078_a_members_first_turn_is_a_turn_of_its_own_with_its_brief() {
    let brief = tqa_types::LeadBrief {
        role: "researcher".into(),
        workspace: tqa_types::WorkspaceMode::MyFiles,
        brief: tqa_types::Brief {
            objective: "o".into(),
            output: "p".into(),
            sources: None,
            boundaries: "b".into(),
        },
    };
    let first = Part {
        lead_brief: Some(brief.clone()),
        ..part("the frame", &[])
    };
    // The brief's turn goes alone, with its brief, even with a person's message waiting behind it.
    let (taken, turn) = join(&[first.clone(), part("a person's message", &[])]);
    assert_eq!(taken, 1);
    assert_eq!(
        turn,
        ClientFrame::UserMessage {
            lead_brief: Some(brief),
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: "the frame".into(),
            attachments: Vec::new(),
            host_keys: Vec::new(),
            left_out: None,
        }
    );
    // A person's message ahead of it goes without it; the brief waits for its own turn.
    let (taken, turn) = join(&[part("earlier", &[]), first]);
    assert_eq!(taken, 1);
    assert!(matches!(
        turn,
        ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            ..
        }
    ));
}

fn woke(watcher: &str, text: &str) -> Part {
    Part {
        origin: Some(Box::new(tqa_types::TurnOrigin::Watcher {
            watcher: watcher.into(),
        })),
        ..part(text, &[])
    }
}

// TEST: GW-U-250
/// A watcher's wakes waiting together go as one turn, its own, each block with its framing (ADR-0042, amended 13 Dec
/// 2026): the real-model check had eight wakes of one watcher waiting behind runs, and each became a run of its own.
/// Another watcher's wake, another task's message and a person's message each stay out of it.
#[test]
fn gw_u_250_a_watcher_s_waiting_wakes_go_as_one_turn() -> Result<(), Box<dyn std::error::Error>> {
    let origin = |watcher: &str| {
        Some(Box::new(tqa_types::TurnOrigin::Watcher {
            watcher: watcher.into(),
        }))
    };
    let (taken, turn) = join(&[
        woke("w4", "Your watcher w4 printed this:\nMARK-1"),
        woke("w4", "Your watcher w4 printed this:\nMARK-2"),
        woke("w3", "Your watcher w3 printed this:\nchat-2.txt"),
        woke("w4", "Your watcher w4 printed this:\nMARK-3"),
    ]);
    assert_eq!(taken, 2);
    assert_eq!(
        turn,
        ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: origin("w4"),
            text: "Your watcher w4 printed this:\nMARK-1\n\nYour watcher w4 printed this:\nMARK-2"
                .into(),
            attachments: Vec::new(),
            host_keys: Vec::new(),
            left_out: None,
        }
    );
    // Each block stays whole, and only the gateway's own words stand between two (GW-I-684).
    let said = ["Anna: hi", "Your watcher w4 ended: all is done."]
        .map(|line| crate::watchers::printed("w4", &[line.to_owned()], 0));
    let (taken, turn) = join(&said.each_ref().map(|text| woke("w4", text)));
    let ClientFrame::UserMessage { text, .. } = turn else {
        return Err("a turn".into());
    };
    assert_eq!((taken, text), (2, said.join("\n\n")));
    // Another task's message is never joined with a watcher's wake, nor a person's words.
    let task = Part {
        origin: Some(Box::new(tqa_types::TurnOrigin::Task {
            task: "01a26ba2-911b-7592-b141-7184b4c65c56".parse()?,
            title: "Shop chat".into(),
            hop: 1,
        })),
        ..part("Task \"Shop chat\" sent you this.", &[])
    };
    assert_eq!(join(&[woke("w1", "a"), task.clone()]).0, 1);
    assert_eq!(join(&[task, woke("w1", "a")]).0, 1);
    assert_eq!(
        join(&[woke("w1", "a"), part("a person's message", &[])]).0,
        1
    );
    // Within one turn's bound: what wouldn't fit waits for the next turn.
    let long = "x".repeat(MAX_USER_MESSAGE_BYTES / 2 + 1);
    assert_eq!(join(&[woke("w1", &long), woke("w1", &long)]).0, 1);
    Ok(())
}
