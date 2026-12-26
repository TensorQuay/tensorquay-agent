//! Contiguous gateway-authoritative history, followed only by the unacknowledged local tail.
use crate::{RuntimeError, RuntimeLimits};
use tqa_types::{Event, Seq, ServerFrame};

/// The journal as the memory keeps it: once, without the text of a tool's output and without the reasoning states that a
/// summary replaced (RT-I-116, RT-I-118). A run takes the frames and gives them back at its end.
pub(crate) struct Kept {
    /// All frames; while a run has them, only what was journaled since.
    frames: Vec<ServerFrame>,
    /// How many there are, those a run has among them, and their encoded bytes.
    count: usize,
    bytes: usize,
    /// The states no summary has replaced yet, and the bytes of each: a run may have the frames when one goes.
    states: Vec<(Seq, usize)>,
    /// Where the last summary ended.
    summarised: Seq,
}
impl Kept {
    pub const fn new() -> Self {
        Self {
            frames: Vec::new(),
            count: 0,
            bytes: 0,
            states: Vec::new(),
            summarised: Seq::ZERO,
        }
    }
    pub fn frames(&self) -> &[ServerFrame] {
        &self.frames
    }
    /// Takes the journal's next frame.
    ///
    /// # Errors
    /// Refuses more frames or bytes than `limits` allow; what the memory lets go of doesn't count.
    pub fn push(&mut self, frame: ServerFrame, limits: RuntimeLimits) -> Result<(), RuntimeError> {
        let frame = match frame {
            ServerFrame::Event {
                seq,
                run_id,
                step,
                ts,
                event,
            } => ServerFrame::Event {
                seq,
                run_id,
                step,
                ts,
                event: tqa_context::kept(event),
            },
            frame => frame,
        };
        if let ServerFrame::Event { seq, event, .. } = &frame {
            match event {
                Event::ReasoningState {
                    item: Some(item), ..
                } => self.states.push((*seq, encoded(item)?)),
                Event::Compaction { through_seq, .. } => self.summarised_through(*through_seq),
                _ => {}
            }
        }
        let bytes = encoded(&frame)?;
        if self.count >= limits.history_frames
            || bytes > limits.history_bytes.saturating_sub(self.bytes)
        {
            return Err(RuntimeError::HistoryFull);
        }
        self.count += 1;
        self.bytes += bytes;
        self.frames.push(frame);
        Ok(())
    }
    fn summarised_through(&mut self, through: Seq) {
        let replaced = self.states.partition_point(|(seq, _)| *seq <= through);
        self.bytes -= self
            .states
            .drain(..replaced)
            .map(|(_, bytes)| bytes)
            .sum::<usize>();
        // What a run has of them, the run lets go of itself.
        tqa_context::forget_states(&mut self.frames, self.summarised, through);
        self.summarised = through;
    }
    /// The frames for a run, or for good.
    pub fn take(&mut self) -> Vec<ServerFrame> {
        std::mem::take(&mut self.frames)
    }
    /// A run's frames, as it was given them, before those journaled since.
    ///
    /// # Errors
    /// Refuses two parts that don't follow each other: the next run would work with a history that lacks something.
    pub fn give_back(&mut self, given: Vec<ServerFrame>) -> Result<(), RuntimeError> {
        let since = std::mem::replace(&mut self.frames, given);
        if let Some(first) = since.first() {
            let mut last = match self.frames.last() {
                Some(frame) => sequence(frame).ok_or(RuntimeError::History)?,
                None => Seq::ZERO,
            };
            advance(&mut last, first)?;
        }
        self.frames.extend(since);
        if self.frames.len() == self.count {
            Ok(())
        } else {
            Err(RuntimeError::History)
        }
    }
}
fn encoded(value: &impl serde::Serialize) -> Result<usize, RuntimeError> {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .map_err(|_| RuntimeError::Frame)
}
pub(crate) fn sequence(frame: &ServerFrame) -> Option<Seq> {
    match frame {
        ServerFrame::Event { seq, .. } | ServerFrame::PermissionRequest { seq, .. } => Some(*seq),
        ServerFrame::Error { seq, .. } => *seq,
        _ => None,
    }
}
/// Joins the complete gateway prefix through its watermark and the WAL tail strictly after it.
///
/// # Errors
/// Refuses gaps, duplicates, out-of-order or unsequenced frames and mismatched WAL record numbers.
pub fn merge_history(
    mut stored: Vec<ServerFrame>,
    tail: Vec<(Seq, ServerFrame)>,
    watermark: Seq,
) -> Result<Vec<ServerFrame>, RuntimeError> {
    let mut last = Seq::ZERO;
    for frame in &stored {
        advance(&mut last, frame)?;
    }
    if last != watermark {
        return Err(RuntimeError::History);
    }
    for (seq, frame) in tail {
        if sequence(&frame) != Some(seq) {
            return Err(RuntimeError::History);
        }
        if seq <= watermark {
            continue;
        }
        advance(&mut last, &frame)?;
        stored.push(frame);
    }
    Ok(stored)
}
pub(crate) fn advance(last: &mut Seq, frame: &ServerFrame) -> Result<(), RuntimeError> {
    let next = sequence(frame).ok_or(RuntimeError::History)?;
    if last.next() != Some(next) {
        return Err(RuntimeError::History);
    }
    *last = next;
    Ok(())
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
