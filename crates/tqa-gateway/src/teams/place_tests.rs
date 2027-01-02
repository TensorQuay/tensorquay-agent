//! GW-U-135: `Conversation.team` as the S6 contract shapes it, for the task's own person and for anyone else.
use super::{
    Attention, Lead, Start, TeamPlace, Title, attention, can_stop, helper_state, slot_place, start,
};
use serde_json::json;
use uuid::Uuid;

fn ids() -> (Uuid, Uuid) {
    (
        Uuid::parse_str("0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6b").unwrap_or_default(),
        Uuid::parse_str("0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6c").unwrap_or_default(),
    )
}

fn lead() -> TeamPlace {
    TeamPlace::Lead {
        id: ids().0,
        state: "running".into(),
        helpers: 3,
        attention: Attention {
            stuck: 1,
            failed: 0,
        },
        waiting_for_you: Some(true),
        round: 2,
    }
}

fn member() -> TeamPlace {
    TeamPlace::Member {
        id: ids().0,
        state: "running".into(),
        lead: Lead {
            id: ids().1,
            title: Some(Title {
                title: Some("Report on Q3".into()),
            }),
        },
        name: Some("researcher".into()),
        workspace: Some("own_copy".into()),
        helper_state: Some("working"),
        can_stop: Some(true),
        start: Some(Start::Copying),
        round: 2,
    }
}

// TEST: GW-U-135
#[test]
fn gw_u_135_the_own_person_gets_every_field() -> Result<(), serde_json::Error> {
    let (team, task) = ids();
    assert_eq!(
        serde_json::to_value(lead().for_viewer(true))?,
        json!({"role": "lead", "id": team, "state": "running", "helpers": 3,
               "attention": {"stuck": 1, "failed": 0}, "waiting_for_you": true, "round": 2})
    );
    assert_eq!(
        serde_json::to_value(member().for_viewer(true))?,
        json!({"role": "member", "id": team, "state": "running", "lead": {"id": task, "title": "Report on Q3"},
               "name": "researcher", "workspace": "own_copy", "helper_state": "working", "can_stop": true, "start": "copying",
               "round": 2})
    );
    // An untitled lead is null, not left out.
    let mut untitled = member();
    if let TeamPlace::Member { lead, .. } = &mut untitled {
        lead.title = Some(Title { title: None });
    }
    assert_eq!(
        serde_json::to_value(untitled)?["lead"],
        json!({"id": task, "title": null})
    );
    Ok(())
}

// TEST: GW-U-135
#[test]
fn gw_u_135_anyone_else_gets_no_content() -> Result<(), serde_json::Error> {
    let (team, task) = ids();
    // SEC-005: counts and ids only; never a name, the lead's title, a helper's state or a question.
    assert_eq!(
        serde_json::to_value(lead().for_viewer(false))?,
        json!({"role": "lead", "id": team, "state": "running", "helpers": 3,
               "attention": {"stuck": 1, "failed": 0}, "round": 2})
    );
    assert_eq!(
        serde_json::to_value(member().for_viewer(false))?,
        json!({"role": "member", "id": team, "state": "running", "lead": {"id": task}, "round": 2})
    );
    Ok(())
}

// TEST: GW-U-135
#[test]
fn gw_u_135_stored_helper_states_read_as_the_contracts() {
    for (stored, shown) in [
        ("starting", "working"),
        ("working", "working"),
        ("waiting", "waiting_lead"),
        ("queued", "queued"),
        ("stuck", "stuck"),
        ("done", "done"),
        ("stopped", "stopped"),
        ("failed", "failed"),
        ("something new", "unknown"),
    ] {
        assert_eq!(helper_state(stored), shown, "{stored}");
    }
}

// TEST: GW-U-409
/// Three pages of helpers that had done nothing all said "Ready. Send a message to begin", to one whose copy had failed, too.
#[test]
fn gw_u_409_a_helper_that_has_done_nothing_says_what_became_of_it() -> Result<(), serde_json::Error>
{
    let notice = |why: &str| format!("Helper researcher couldn't start: {why}.");
    for (stored, files, why, said) in [
        ("starting", "forking", None, Some("copying")),
        ("starting", "failed", None, Some("copying")),
        ("starting", "ready", None, Some("starting")),
        ("queued", "ready", None, Some("starting")),
        ("working", "ready", None, Some("starting")),
        (
            "failed",
            "failed",
            Some("the copy of the lead task's files couldn't be made"),
            Some("copy_failed"),
        ),
        (
            "failed",
            "failed",
            Some("the copy of the lead task's files couldn't be made; start it again"),
            Some("copy_failed"),
        ),
        (
            "failed",
            "failed",
            Some("the server restarted while the lead task's files were copied; start it again"),
            Some("copy_restart"),
        ),
        (
            "failed",
            "failed",
            Some(
                "the lead task's files are too large for a copy; start it on the lead's own files",
            ),
            Some("copy_too_large"),
        ),
        (
            "failed",
            "ready",
            Some("its brief couldn't reach it within 10 minutes"),
            Some("no_brief"),
        ),
        // Words of another version, or none: what its files say.
        (
            "failed",
            "failed",
            Some("something new"),
            Some("copy_failed"),
        ),
        ("failed", "ready", None, Some("no_brief")),
        ("stopped", "ready", None, None),
        ("stuck", "ready", None, None),
        ("waiting", "ready", None, None),
        ("done", "ready", None, None),
    ] {
        let found = start((stored, false), files, why.map(notice).as_deref());
        assert_eq!(
            serde_json::to_value(found)?,
            json!(said),
            "{stored} {files} {why:?}"
        );
    }
    // Its environment didn't start: a message starts it, so nothing keeps its person from writing.
    let environment = notice("its environment didn't start");
    assert_eq!(start(("failed", true), "ready", Some(&environment)), None);
    Ok(())
}

// TEST: GW-U-168
#[test]
fn gw_u_168_stop_is_offered_for_what_stop_member_would_stop() {
    for (stored, failed_run, stoppable) in [
        ("starting", false, true),
        ("queued", false, true),
        ("working", false, true),
        ("waiting", false, true),
        ("stuck", false, true),
        ("done", false, true),
        // A helper whose run failed keeps its seat until stopped; one that couldn't start has nothing to stop.
        ("failed", true, true),
        ("failed", false, false),
        ("stopped", false, false),
    ] {
        assert_eq!(
            can_stop(true, stored, failed_run),
            stoppable,
            "{stored} {failed_run}"
        );
        assert!(
            !can_stop(false, stored, failed_run),
            "a team that isn't running stops no one: {stored}"
        );
    }
}

// TEST: GW-U-169
/// A running team's lead shows its stuck and failed helpers; a stopping or ended one shows none, so the task list's red
/// means something needs the person now.
#[test]
fn gw_u_169_an_ended_teams_lead_counts_no_stuck_or_failed_helper() {
    assert_eq!(
        attention(true, 1, 2),
        Attention {
            stuck: 1,
            failed: 2
        }
    );
    assert_eq!(
        attention(false, 1, 2),
        Attention {
            stuck: 0,
            failed: 0
        }
    );
    assert_eq!(
        attention(false, 0, 0),
        Attention {
            stuck: 0,
            failed: 0
        }
    );
}

// TEST: GW-U-340
#[test]
fn gw_u_340_the_team_keeps_the_reason_without_inventing_a_slot() -> Result<(), serde_json::Error> {
    use super::Wait;
    for (reason, has_place) in [
        ("slot", true),
        ("workspace", false),
        ("own_sandbox", false),
        ("desktop_sessions", false),
        ("own_limit", true),
        ("future_reason", true),
    ] {
        for ahead in [0, tqa_types::MAX_QUEUE_AHEAD] {
            let input = json!({"ahead": ahead, "reason": reason});
            let position: tqa_types::QueuePosition = serde_json::from_value(input)?;
            let wait = serde_json::to_value(Wait::from(position))?;
            assert_eq!(wait["position"], json!(has_place.then_some(ahead + 1)));
            if reason == "future_reason" {
                assert!(wait.get("reason").is_none());
            } else {
                assert_eq!(wait["reason"], reason);
            }
        }
    }
    let old: tqa_types::QueuePosition = serde_json::from_value(json!({"ahead": 0}))?;
    assert_eq!(
        serde_json::to_value(Wait::from(old))?,
        json!({"position": 1})
    );
    assert_eq!(
        serde_json::to_value(Wait::default())?,
        json!({"position": null})
    );
    Ok(())
}

// TEST: GW-U-199
// A review before 17.0 (GW-I-303's real-world case): a helper on the lead's files waiting for its turn on them read
// "Waiting for a slot (next)". Its place counts from 1 in the slot queue only; a wait for the workspace, its own
// sandbox or a Desktop has none.
#[test]
fn gw_u_199_a_helper_has_a_place_only_in_the_slot_queue() -> Result<(), tqa_types::FrameError> {
    use tqa_types::{QueuePosition, QueueReason};
    let at = QueuePosition::new;
    assert_eq!(slot_place(at(0)?.with_reason(QueueReason::Slot)), Some(1));
    assert_eq!(slot_place(at(2)?.with_reason(QueueReason::Slot)), Some(3));
    assert_eq!(
        slot_place(at(0)?.with_reason(QueueReason::OwnLimit)),
        Some(1)
    );
    assert_eq!(slot_place(at(0)?.with_reason(QueueReason::Workspace)), None);
    assert_eq!(
        slot_place(at(0)?.with_reason(QueueReason::OwnSandbox)),
        None
    );
    assert_eq!(
        slot_place(at(1)?.with_reason(QueueReason::DesktopSessions)),
        None
    );
    // An older gateway's position without a reason was a slot's.
    assert_eq!(slot_place(at(4)?), Some(5));
    assert_eq!(slot_place(at(tqa_types::MAX_QUEUE_AHEAD)?), Some(10_001));
    Ok(())
}
