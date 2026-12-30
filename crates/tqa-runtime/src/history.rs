//! Contiguous gateway-authoritative history, followed only by the unacknowledged local tail.
use crate::{RuntimeError, RuntimeLimits};
use tqa_context::Standing;
use tqa_types::{Event, LeftOutPart, Seq, ServerFrame};

/// The journal as the memory keeps it: from the task's last summary on ([`tqa_context::from_summary`], RT-I-123), with one event
/// for each part that is left out, once, without the text of a tool's output and without the reasoning states that a summary
/// replaced (RT-I-116, RT-I-118). A run takes the frames and gives them back at its end.
pub(crate) struct Kept {
    /// All frames; while a run has them, only what was journaled since.
    frames: Vec<ServerFrame>,
    /// How many there are, those a run has among them, and their encoded bytes.
    count: usize,
    bytes: usize,
    /// The states no summary has replaced yet, and the bytes of each: a run may have the frames when one goes.
    states: Vec<(Seq, usize)>,
    /// As far as states were let go: where the summary ended that reached furthest. When one counts that ends earlier, turns are
    /// back whose states aren't here ([`Self::lacks`]).
    summarised: Seq,
    /// There was a summary or a choice since the frames were last cut.
    due: bool,
    /// Every choice of the journal, while it is read a second time.
    choices: Option<Vec<Vec<LeftOutPart>>>,
    /// A run has the frames.
    lent: bool,
}
impl Kept {
    pub const fn new() -> Self {
        Self {
            frames: Vec::new(),
            count: 0,
            bytes: 0,
            states: Vec::new(),
            summarised: Seq::ZERO,
            due: false,
            choices: None,
            lent: false,
        }
    }
    /// For a journal that is read again, whose choices are all known: only the summaries that count at its end let go of
    /// anything ([`Self::loaded`]).
    pub fn for_choices(choices: Vec<Vec<LeftOutPart>>) -> Self {
        Self {
            choices: Some(choices),
            ..Self::new()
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
        if let ServerFrame::Event { event, .. } = &frame {
            match event {
                Event::Compaction { through_seq, .. } if self.choices.is_none() => {
                    self.summarised_through(*through_seq);
                    self.due = true;
                }
                Event::Compaction { .. } | Event::HistoryLeftOut { .. } => self.due = true,
                // Loaded as it was cut.
                Event::HistoryHead(head) => self.summarised = head.summary,
                _ => {}
            }
        }
        let bytes = size(&frame)?;
        if self.count >= limits.history_frames
            || bytes > limits.history_bytes.saturating_sub(self.bytes)
        {
            return Err(RuntimeError::HistoryFull);
        }
        self.count += 1;
        self.bytes += bytes;
        self.states.extend(state(&frame)?);
        self.frames.push(frame);
        self.cut()
    }
    /// Lets go of what lies before the run of the summary that counts and of what is left out, once there is a new summary or
    /// choice and no run has the frames.
    fn cut(&mut self) -> Result<(), RuntimeError> {
        if self.lent || !std::mem::take(&mut self.due) {
            return Ok(());
        }
        let choices = self.choices.as_deref();
        let cut = tqa_context::from_summary_with(&self.frames, choices);
        let changed = cut.is_some();
        self.frames = cut.unwrap_or_else(|| std::mem::take(&mut self.frames));
        if choices.is_some()
            && let Ok(Standing::Whole(Some(through))) = tqa_context::standing(&self.frames, choices)
        {
            self.summarised_through(through);
        }
        if changed { self.counted() } else { Ok(()) }
    }
    fn summarised_through(&mut self, through: Seq) {
        if through <= self.summarised {
            return;
        }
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
    /// The journal that was read again is here to its end: from now on a summary counts as it comes.
    pub fn loaded(mut self) -> Result<Self, RuntimeError> {
        self.due = true;
        self.cut()?;
        self.choices = None;
        Ok(self)
    }
    /// Whether what was loaded is a history that lacks nothing its last choice needs.
    pub fn is_whole(&self) -> Result<bool, RuntimeError> {
        let standing =
            tqa_context::standing(&self.frames, None).map_err(|_| RuntimeError::History)?;
        Ok(standing != Standing::Lacking)
    }
    /// Whether what a run needs isn't all here, with the choice that the journal has or with a new one, `chosen`: a part that
    /// was let go is back, or turns whose states were. A choice that no journal bears out lacks nothing; the run says so.
    pub fn lacks(&self, chosen: Option<&Vec<LeftOutPart>>) -> Result<bool, RuntimeError> {
        let last = tqa_context::last_choice(&self.frames).map(|(_, parts)| parts);
        let chosen = chosen.filter(|chosen| chosen.as_slice() != last.unwrap_or_default());
        if last.is_none() && chosen.is_none() {
            return Ok(false);
        }
        let standing = tqa_context::standing(&self.frames, chosen.map(std::slice::from_ref));
        Ok(match standing.map_err(|_| RuntimeError::History)? {
            Standing::Whole(through) => through.unwrap_or(Seq::ZERO) < self.summarised,
            Standing::Lacking => true,
            Standing::Unreadable => false,
        })
    }
    /// The frames for a run, or for good.
    pub fn take(&mut self) -> Vec<ServerFrame> {
        self.lent = true;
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
        self.lent = false;
        if self.frames.len() == self.count {
            self.cut()
        } else {
            Err(RuntimeError::History)
        }
    }
    /// The same for a run that loaded the history again: `loaded` lent it these frames. The run's first events are among them;
    /// they are taken as they were journaled.
    ///
    /// # Errors
    /// As [`Self::give_back`].
    pub fn give_back_loaded(
        &mut self,
        mut given: Vec<ServerFrame>,
        mut loaded: Self,
        limits: RuntimeLimits,
    ) -> Result<(), RuntimeError> {
        let since = std::mem::take(&mut self.frames);
        let first = since.first().and_then(sequence);
        given.truncate(given.partition_point(|frame| first.is_none() || sequence(frame) < first));
        let mut last = given
            .last()
            .and_then(sequence)
            .ok_or(RuntimeError::History)?;
        loaded.frames = given;
        loaded.lent = false;
        loaded.counted()?;
        *self = loaded;
        since.into_iter().try_for_each(|frame| {
            advance(&mut last, &frame)?;
            self.push(frame, limits)
        })
    }
    /// Counts what is held.
    fn counted(&mut self) -> Result<(), RuntimeError> {
        self.bytes = self.frames.iter().map(size).sum::<Result<_, _>>()?;
        self.count = self.frames.len();
        let states = self.frames.iter().map(state);
        self.states = states
            .filter_map(Result::transpose)
            .collect::<Result<_, _>>()?;
        Ok(())
    }
}
/// A reasoning state's sequence and size, when `frame` is one that is still here.
fn state(frame: &ServerFrame) -> Result<Option<(Seq, usize)>, RuntimeError> {
    match frame {
        ServerFrame::Event {
            seq,
            event: Event::ReasoningState {
                item: Some(item), ..
            },
            ..
        } => Ok(Some((*seq, encoded(item)?))),
        _ => Ok(None),
    }
}
fn size(frame: &ServerFrame) -> Result<usize, RuntimeError> {
    tqa_context::held_bytes(frame).map_err(|_| RuntimeError::Frame)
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
/// The sequence before a history's first event: zero, or where one that was cut begins.
pub(crate) fn before(frames: &[ServerFrame]) -> Seq {
    match frames.first() {
        Some(
            frame @ ServerFrame::Event {
                event: Event::HistoryHead(_) | Event::PutAway(_),
                ..
            },
        ) => tqa_context::first_sequence(frame)
            .and_then(Seq::previous)
            .unwrap_or(Seq::ZERO),
        _ => Seq::ZERO,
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
    let mut last = before(&stored);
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
    // What stands for a part that was put away stands for all of it.
    if last.next() != tqa_context::first_sequence(frame) {
        return Err(RuntimeError::History);
    }
    *last = next;
    Ok(())
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
