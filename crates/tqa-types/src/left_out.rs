//! What a person left out of their task when they went back to an earlier point (revision 19, ADR-0048), and what kind of
//! failure ended a run.
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

use crate::{ErrorCode, MAX_LEFT_OUT_PARTS, Seq};

/// One part of a task that the model gets nothing of: whole turns, from a message to the last event before the point where
/// the person went on. Everything in it stays in the history.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LeftOutPart {
    /// The sequence of its first message.
    pub from: Seq,
    /// The sequence of its last event.
    pub through: Seq,
}

/// A list of parts that can't be true of any history.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum InvalidLeftOut {
    /// More than [`MAX_LEFT_OUT_PARTS`].
    #[error("left_out: expected at most 64 parts")]
    TooMany,
    /// A part begins at zero or ends before it begins.
    #[error("left_out: a part ends before it begins")]
    Backwards,
    /// Two parts overlap or stand in the wrong order.
    #[error("left_out: parts overlap or are out of order")]
    OutOfOrder,
}

/// Checks a list of parts by itself; whether the journal bears it out only the journal's reader can say.
///
/// # Errors
/// Names what is wrong with the list.
pub fn validate_left_out(parts: &[LeftOutPart]) -> Result<(), InvalidLeftOut> {
    if parts.len() > MAX_LEFT_OUT_PARTS {
        return Err(InvalidLeftOut::TooMany);
    }
    if parts
        .iter()
        .any(|part| part.from == Seq::ZERO || part.through < part.from)
    {
        return Err(InvalidLeftOut::Backwards);
    }
    if parts.windows(2).any(|pair| pair[1].from <= pair[0].through) {
        return Err(InvalidLeftOut::OutOfOrder);
    }
    Ok(())
}

pub(crate) fn parts<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<LeftOutPart>, D::Error> {
    let parts = Vec::deserialize(deserializer)?;
    validate_left_out(&parts).map_err(D::Error::custom)?;
    Ok(parts)
}

/// Parses a message's list; `null` is refused (leave the field out for "unchanged").
pub(crate) fn choice<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<LeftOutPart>>, D::Error> {
    parts(deserializer).map(Some)
}

/// What kind of failure ended a run (`run.failed`'s `failure`, revision 19): what a person can do about it, and whether
/// lines that wait for the task go by themselves.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunFailure {
    /// The provider refused what was sent: the same conversation is refused again.
    Refused,
    /// Somebody has to act first: a key, the account, a model's name, a full disk.
    ActionNeeded,
    /// It may pass by itself, or with another message.
    Passing,
}

impl RunFailure {
    /// The kind of a run's failure by its code alone; a provider's error knows more about itself (`tqa_llm`).
    #[must_use]
    pub const fn of(code: ErrorCode) -> Self {
        match code {
            ErrorCode::LeftOutUnreadable
            | ErrorCode::WorkspaceQuota
            | ErrorCode::StateQuota
            | ErrorCode::EgressDenied
            | ErrorCode::ApprovalsRemoved
            | ErrorCode::DecisionStop => Self::ActionNeeded,
            _ => Self::Passing,
        }
    }
}
