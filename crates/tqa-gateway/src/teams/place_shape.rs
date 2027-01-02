//! The shape of a task's place in an agent team and who sees what of it (ADR-0034, the slice S6 contract, SEC-005):
//! the task's own person gets every field, anyone else only the role, the team's id and state, a lead's counts and a
//! member's lead id. The 100 % class (ENGINEERING-GUARDRAILS §2.2, a permission rule): every branch unit-tested here;
//! the reads that fill it are `place`'s.
use serde::Serialize;
use uuid::Uuid;

/// A task's place in an agent team.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum TeamPlace {
    /// The task leads the team.
    Lead {
        /// The team.
        id: Uuid,
        /// `running`, `stopping` or `ended`.
        state: String,
        /// Its helpers now, deleted ones not counted.
        helpers: u32,
        /// How many of them are stuck or failed.
        attention: Attention,
        /// A `person_question` is unanswered (its own person only).
        #[serde(skip_serializing_if = "Option::is_none")]
        waiting_for_you: Option<bool>,
        /// The team's current round (ADR-0034's rounds amendment, A5).
        round: u32,
    },
    /// The task is a helper of the team's lead.
    Member {
        /// The team.
        id: Uuid,
        /// `running`, `stopping` or `ended`.
        state: String,
        /// The lead task.
        lead: Lead,
        /// The helper's name (its own person only).
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Whose files the helper works on (its own person only).
        #[serde(skip_serializing_if = "Option::is_none")]
        workspace: Option<String>,
        /// The helper's state (its own person only).
        #[serde(skip_serializing_if = "Option::is_none")]
        helper_state: Option<&'static str>,
        /// Whether its person's Stop helper would stop it now (its own person only; [`can_stop`]).
        #[serde(skip_serializing_if = "Option::is_none")]
        can_stop: Option<bool>,
        /// What became of a helper that has done nothing yet (its own person only; [`start`]).
        #[serde(skip_serializing_if = "Option::is_none")]
        start: Option<Start>,
        /// The team's current round (A5).
        round: u32,
    },
}

/// What became of a helper that has done nothing yet: a page without a transcript has nothing else to say it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    /// Its copy of the lead's files is being made, or waits in line.
    Copying,
    /// Its brief is on its way: it waits for a place, the files or its environment.
    Starting,
    /// It couldn't start: the copy failed.
    CopyFailed,
    /// It couldn't start: the files are too large for a copy.
    CopyTooLarge,
    /// It couldn't start: the server restarted while the files were copied.
    CopyRestart,
    /// It couldn't start: its brief couldn't reach it.
    NoBrief,
}

/// The [`Start`] of a helper whose task has no history: by its `stored` state, whether that is a run's or a start's failure
/// (`failed_run`), its workspace's state and the last notice of its failure to the lead. None for one that was stopped, and for
/// one whose environment didn't start: a message to that one starts it, with its brief first (GW-I-842).
pub(crate) fn start(
    (stored, failed_run): (&str, bool),
    workspace: &str,
    notice: Option<&str>,
) -> Option<Start> {
    match stored {
        // A copy that just failed fails its helper within seconds, with the reason.
        "starting" if workspace != "ready" => Some(Start::Copying),
        "starting" | "queued" | "working" => Some(Start::Starting),
        "failed" if !failed_run => Some(notice.and_then(told).unwrap_or(if workspace == "ready" {
            Start::NoBrief
        } else {
            Start::CopyFailed
        })),
        _ => None,
    }
}

/// The reason in the gateway's own words to the lead (`first_turn`), as the page reads them too (WEB-U-735, WEB-U-834).
fn told(notice: &str) -> Option<Start> {
    [
        (
            "couldn't start: the copy of the lead task's files",
            Start::CopyFailed,
        ),
        (
            "couldn't start: the server restarted while",
            Start::CopyRestart,
        ),
        (
            "couldn't start: the lead task's files are too large",
            Start::CopyTooLarge,
        ),
        (
            "couldn't start: its brief couldn't reach it",
            Start::NoBrief,
        ),
    ]
    .into_iter()
    .find_map(|(words, start)| notice.contains(words).then_some(start))
}

/// A lead's helpers that need attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Attention {
    /// Stuck helpers.
    pub stuck: u32,
    /// Failed helpers.
    pub failed: u32,
}

/// A member's lead task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Lead {
    /// The lead task's id.
    pub id: Uuid,
    /// Its title as its person sees it: present for its own person only, and null there when untitled.
    #[serde(flatten)]
    pub title: Option<Title>,
}

/// A lead task's title, for its own person (`null` when untitled).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Title {
    /// The title.
    pub title: Option<String>,
}

impl TeamPlace {
    /// The place as `viewer` may see it: the task's own person sees everything, anyone else only what isn't content.
    pub(super) fn for_viewer(self, own: bool) -> Self {
        if own {
            return self;
        }
        match self {
            Self::Lead {
                id,
                state,
                helpers,
                attention,
                round,
                ..
            } => Self::Lead {
                id,
                state,
                helpers,
                attention,
                waiting_for_you: None,
                round,
            },
            Self::Member {
                id,
                state,
                lead,
                round,
                ..
            } => Self::Member {
                id,
                state,
                lead: Lead {
                    id: lead.id,
                    title: None,
                },
                name: None,
                workspace: None,
                helper_state: None,
                can_stop: None,
                start: None,
                round,
            },
        }
    }
}

/// A helper's state as people read it: the stored one, with `starting` shown as `working` (its first turn is going
/// out) and `waiting` as `waiting_lead`.
pub(crate) fn helper_state(stored: &str) -> &'static str {
    match stored {
        "starting" | "working" => "working",
        "waiting" => "waiting_lead",
        "queued" => "queued",
        "stuck" => "stuck",
        "done" => "done",
        "stopped" => "stopped",
        "failed" => "failed",
        _ => "unknown",
    }
}

/// Whether a stop would stop a helper with this stored state, as `stop_member` decides: only while its team runs, and
/// not one already stopped or that couldn't start (`failed` without `failed_run`). A helper whose run failed keeps its
/// seat until it is stopped, so a page that hid Stop for every failed helper left that seat taken (GW-I-260).
pub(crate) fn can_stop(team_running: bool, stored: &str, failed_run: bool) -> bool {
    team_running
        && match stored {
            "stopped" => false,
            "failed" => failed_run,
            _ => true,
        }
}

/// A lead's helpers that need its person, as the task list shows them: stuck and failed ones while the team runs, none
/// once it has stopped, since nothing in an ended team waits on anyone (GW-U-169; before 17.0, an ended team's
/// "1 failed" stayed red in the list for good).
pub(crate) fn attention(team_running: bool, stuck: u32, failed: u32) -> Attention {
    if team_running {
        Attention { stuck, failed }
    } else {
        Attention {
            stuck: 0,
            failed: 0,
        }
    }
}

/// The reason and the slot number must come from the same admission observation.
#[derive(Default, Serialize)]
pub(super) struct Wait {
    position: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<WaitReason>,
}

/// Why a queued helper has no turn yet.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum WaitReason {
    /// It has its place and its sandbox starts: it left the line, and its first turn hasn't begun (GW-I-759).
    Starting,
    /// What it waits for in the line.
    #[serde(untagged)]
    Line(tqa_types::QueueReason),
}

impl Wait {
    /// A helper that has its place and no turn yet.
    pub(super) const STARTING: Self = Self {
        position: None,
        reason: Some(WaitReason::Starting),
    };
}

impl From<tqa_types::QueuePosition> for Wait {
    fn from(position: tqa_types::QueuePosition) -> Self {
        Self {
            position: slot_place(position),
            reason: position.reason().map(WaitReason::Line),
        }
    }
}

/// A queued helper's place in the slot queue, counted from 1 (1 is next), as the team answer gives it; none while it
/// waits for anything else: its turn on the workspace (a helper on the lead's files), its own sandbox or a Desktop
/// (GW-U-199). Behind its person's own limit it keeps its place: without one, a helper on the lead's files would read
/// as waiting for them. A position without a reason is an older gateway's slot place.
#[must_use]
pub fn slot_place(position: tqa_types::QueuePosition) -> Option<u32> {
    match position.reason() {
        None | Some(tqa_types::QueueReason::Slot | tqa_types::QueueReason::OwnLimit) => {
            position.ahead().checked_add(1)
        }
        Some(_) => None,
    }
}

#[cfg(test)]
#[path = "place_tests.rs"]
mod tests;
