//! What a history that begins at its last summary has to know of the part before, and what stays of a part that was left out.
use crate::{LeftOutPart, RunId, Seq, ServerFrame, ToolCallId};
use serde::{Deserialize, Serialize};

/// The number of the form in which a [`HistoryHead`] is stored and sent. It goes up with every change of its fields or of what one
/// of them says: a head of another form is as good as none, or a later version would read an old one as complete.
pub const HISTORY_HEAD_FORM: u32 = 1;

/// What a request begins with, before the first event of a cut history: in this order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    /// The first message that is in.
    FirstMessage,
    /// The summary, with the notes it folded.
    Summary,
    /// The line where the person went back to, behind a part that they left out (ADR-0048).
    Line(String),
}

/// The one event that stands before a history cut at its last summary that counts, with the sequence before [`Self::begin`], so
/// that the list has no gap. It is made for a reader and never journaled: no frame that is stored or sent can hold one
/// (CTX-U-035). The gateway keeps it beside the task and gives it to the task's runtime alone, as a field of its own
/// ([`HISTORY_HEAD_FORM`], PROTO-U-058).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryHead {
    /// The first event behind it: the message that opened the run in which that summary's boundary lies.
    pub begin: Seq,
    /// That boundary, the last sequence the summary replaced.
    pub summary: Seq,
    /// Where the last summary before the beginning that counts ended. One behind it that ends there too is passed over, and one
    /// that ends earlier is no history, as in the whole of it.
    pub summarised_before: Option<Seq>,
    /// The first message that is in, as it was sent: it stands in every request. None when that is the beginning itself.
    pub first_message: Option<ServerFrame>,
    /// A summary has filed it, so the model gets its beginning and its end (CORE-E-047).
    pub first_message_filed: bool,
    /// What every request begins with. Without the summary in it, the turns behind the beginning say where that one stands.
    pub opening: Vec<Opening>,
    /// The parts before the beginning that are left out: a choice behind it that says anything else of what lies before needs the
    /// whole history.
    pub left_out: Vec<LeftOutPart>,
    /// The choice that was in force at the beginning, with its event's sequence: for the summaries made before the next one, and for
    /// the history file, which says of which choice it is.
    pub chosen: Option<(Seq, Vec<LeftOutPart>)>,
    /// Where parts end before the beginning: from the last turn's start to the last event before the next one. All ends in such a
    /// stretch leave out the same, as nothing behind a run's end is a turn.
    pub ends: Vec<(Seq, Seq)>,
    /// The last change of the environment.
    pub environment: Option<Box<ServerFrame>>,
    /// How the project's set-up ended.
    pub set_up: Option<Box<ServerFrame>>,
    /// The notes as they were last written, in what is in.
    pub notes: Option<String>,
    /// What requests were counted at, in order: for each route its newest usable count, and when that one had images, which may
    /// read low, the newest without any. Of the routes used last, sixteen at most.
    pub counts: Vec<ServerFrame>,
}

/// What stays in memory of a part that the person left out, in its place: it has the part's last sequence. As [`HistoryHead`],
/// it is never journaled. A choice that doesn't leave out exactly this part needs the whole history.
#[derive(Clone, Debug, PartialEq)]
pub struct PutAway {
    /// The part.
    pub part: LeftOutPart,
    /// What the line where the person went back to names: files and pages, quoted, and whether a command printed something.
    pub sources: Vec<String>,
    /// See [`Self::sources`].
    pub command: bool,
    /// The last choice made in it, when there was one, with its event's sequence.
    pub chosen: Option<(Seq, Vec<LeftOutPart>)>,
    /// The summaries made in it that tell of nothing in it: such a one can still count.
    pub summaries: Vec<SummaryInside>,
    /// The calls in it that nobody answered: their results come behind it.
    pub open: Vec<OpenCall>,
    /// As [`HistoryHead::ends`], in the part.
    pub ends: Vec<(Seq, Seq)>,
    /// Every change of the environment in it: the agent has to know where it runs.
    pub environments: Vec<ServerFrame>,
    /// How the project's set-up ended, if it ended in it.
    pub set_up: Option<Box<ServerFrame>>,
    /// As [`HistoryHead::counts`], of the requests in it.
    pub counts: Vec<ServerFrame>,
}

/// A call without a result, of a run that has ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenCall {
    /// Its run.
    pub run_id: RunId,
    /// Its step.
    pub step: u32,
    /// The call.
    pub call_id: ToolCallId,
}

/// A summary whose own event lies in a part that is put away.
#[derive(Clone, Debug, PartialEq)]
pub struct SummaryInside {
    /// The event.
    pub event: ServerFrame,
    /// What was left out when it was made.
    pub left_out: Vec<LeftOutPart>,
}
