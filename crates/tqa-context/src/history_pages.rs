//! The task's history file from its journal, page by page (CTX-U-042). A file that was never made, or couldn't be written, has to
//! be made from the task's first event, and a long task's journal is more than its environment can hold.
use crate::{
    ProjectionError,
    compaction::{HISTORY_HEADER, first_section, sections},
    from_summary_with,
    history::History,
};
use std::io::Write;
use tqa_types::{Event, LeftOutPart, Seq, ServerFrame};

/// Why the file couldn't be made.
#[derive(Debug, thiserror::Error)]
pub enum HistoryPagesError {
    /// The pages aren't a task's history.
    #[error(transparent)]
    History(#[from] ProjectionError),
    /// The text couldn't be written.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// What has to be held at once is more than the bound.
    #[error("the task's longest stretch between two summaries is more than may be held")]
    TooLarge,
}

/// The most frames, and bytes of them, that are held at once.
#[derive(Clone, Copy, Debug)]
pub struct HeldBound {
    /// Frames.
    pub frames: usize,
    /// Encoded bytes.
    pub bytes: usize,
}

/// Takes a journal page by page and writes what [`crate::recorded_history_with`] makes of the whole of it. With each summary its
/// section is written, and only the history from that summary on ([`crate::from_summary`]) is kept: every turn that a later one can
/// replace is in it.
pub struct HistoryPages<W: Write> {
    out: W,
    first_message: bool,
    choices: Vec<Vec<LeftOutPart>>,
    held: Vec<ServerFrame>,
    bytes: usize,
    bound: HeldBound,
    /// As far as reasoning states were let go.
    summarised: Seq,
    begun: bool,
    through: Option<Seq>,
}

impl<W: Write> HistoryPages<W> {
    /// For a file in `out`, with the task's long first message before all else when the model is to get it cut
    /// (`first_message`). `choices` are all in the journal of what is left out, the last one in force: which turns belong into the
    /// file is known only at the journal's end. A long run has no summary to cut it at, so what is held has a `bound` (CTX-U-043).
    pub const fn new(
        out: W,
        first_message: bool,
        choices: Vec<Vec<LeftOutPart>>,
        bound: HeldBound,
    ) -> Self {
        Self {
            out,
            first_message,
            choices,
            held: Vec::new(),
            bytes: 0,
            bound,
            summarised: Seq::ZERO,
            begun: false,
            through: None,
        }
    }

    /// Takes the journal's next page.
    ///
    /// # Errors
    /// Rejects what is no history, as [`crate::project`] does, and more than the bound; an I/O error.
    pub fn take(&mut self, frames: Vec<ServerFrame>) -> Result<(), HistoryPagesError> {
        for frame in frames {
            let frame = as_held(frame);
            let summary = match &frame {
                ServerFrame::Event {
                    event: Event::Compaction { through_seq, .. },
                    ..
                } => Some(*through_seq),
                _ => None,
            };
            let bytes = crate::held_bytes(&frame).map_err(std::io::Error::from)?;
            if self.held.len() >= self.bound.frames
                || bytes > self.bound.bytes.saturating_sub(self.bytes)
            {
                return Err(HistoryPagesError::TooLarge);
            }
            self.bytes += bytes;
            self.held.push(frame);
            if let Some(through) = summary {
                self.write(false)?;
                self.cut(through)?;
            }
        }
        Ok(())
    }

    /// Lets go of what no later summary can replace, now that one through `through` is written.
    fn cut(&mut self, through: Seq) -> Result<(), HistoryPagesError> {
        self.held = from_summary_with(&self.held, Some(&self.choices))
            .unwrap_or_else(|| std::mem::take(&mut self.held));
        // With a choice an earlier summary may be the one that counts, whose turns are replaced once more.
        if self.choices.is_empty() && through > self.summarised {
            crate::forget_states(&mut self.held, self.summarised, through);
            self.summarised = through;
        }
        self.bytes = self
            .held
            .iter()
            .map(crate::held_bytes)
            .sum::<Result<_, _>>()
            .map_err(std::io::Error::from)?;
        Ok(())
    }

    /// Writes the sections of the summaries that have come since the last one, and before the first what stands before them all.
    fn write(&mut self, ended: bool) -> Result<(), HistoryPagesError> {
        let history = History::parse_whole(&self.held, Some(&self.choices))?;
        history.readable()?;
        // Before the first summary that counts the first message that is in may not have come yet.
        if !self.begun && (ended || history.compacted.is_some()) {
            self.begun = true;
            self.out.write_all(HISTORY_HEADER.as_bytes())?;
            if self.first_message {
                self.out.write_all(first_section(&history).as_bytes())?;
            }
        }
        let (out, written) = (&mut self.out, &mut self.through);
        sections(&history, *written, |through, text| {
            out.write_all(text.as_bytes())?;
            *written = Some(through);
            Ok(())
        })
    }

    /// What was written to, once the file is finished.
    pub fn into_inner(self) -> W {
        self.out
    }

    /// How many frames are held.
    #[must_use]
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// Once the last page was taken: the last sequence the file is complete through.
    ///
    /// # Errors
    /// As [`Self::take`].
    pub fn finish(&mut self) -> Result<Option<Seq>, HistoryPagesError> {
        self.write(true)?;
        self.out.flush()?;
        Ok(self.through)
    }
}

/// `frame` as the memory holds it: without the text of a tool's output, which nothing reads back.
fn as_held(frame: ServerFrame) -> ServerFrame {
    match frame {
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
            event: crate::kept(event),
        },
        frame => frame,
    }
}
