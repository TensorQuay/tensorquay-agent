//! What the memory keeps of the journal. The log, the link and the store have every event whole.
use std::io::Write;
use tqa_types::{Event, Opening, Seq, ServerFrame};

/// `event` as the memory keeps it: a `tool.output` without its text, any other as it is. Nothing reads that text back: the
/// model gets the call's `tool.result`, which holds it again. The event itself stays, as the sequence has no gaps.
#[must_use]
pub fn kept(event: Event) -> Event {
    match event {
        Event::ToolOutput {
            call_id,
            chunk,
            last,
            data: _,
        } => Event::ToolOutput {
            call_id,
            chunk,
            last,
            data: String::new(),
        },
        event => event,
    }
}

/// Lets go of the reasoning states after `after` through `through`, the last event that a summary replaced: a step is replaced
/// whole or not at all, and a replaced one is never replayed, summarised again or written to the history file. Each keeps
/// its record and its size, as one over the bounds does (ADR-0027). `after` is where the summary before it ended.
pub fn forget_states(frames: &mut [ServerFrame], after: Seq, through: Seq) {
    for frame in frames.iter_mut().rev() {
        let ServerFrame::Event { seq, event, .. } = frame else {
            continue;
        };
        if *seq <= after {
            break;
        }
        if *seq <= through
            && let Event::ReasoningState { item, .. } = event
        {
            *item = None;
        }
    }
}

/// How much `frame` counts as held: its bytes as JSON; a head, and what is left of a part that was put away, have no such form, so they count what they hold.
///
/// # Errors
/// A frame that can't be written as JSON.
pub fn held_bytes(frame: &ServerFrame) -> Result<usize, serde_json::Error> {
    let ServerFrame::Event { event, .. } = frame else {
        return encoded(frame);
    };
    let words = |words: &[String]| words.iter().map(String::len).sum::<usize>();
    let (held, frames): (usize, Vec<&ServerFrame>) = match event {
        Event::HistoryHead(head) => {
            let lines = head.opening.iter().map(|item| match item {
                Opening::Line(line) => line.len(),
                Opening::FirstMessage | Opening::Summary => 0,
            });
            let one = [&head.environment, &head.set_up];
            let frames = head.first_message.iter().chain(&head.counts);
            (
                lines.sum::<usize>() + head.notes.as_ref().map_or(0, String::len),
                frames
                    .chain(one.into_iter().filter_map(Option::as_deref))
                    .collect(),
            )
        }
        Event::PutAway(away) => {
            let summaries = away.summaries.iter().map(|inside| &inside.event);
            let frames = away.environments.iter().chain(&away.counts);
            (
                words(&away.sources),
                frames
                    .chain(away.set_up.as_deref())
                    .chain(summaries)
                    .collect(),
            )
        }
        _ => return encoded(frame),
    };
    frames
        .into_iter()
        .try_fold(held, |sum, frame| Ok(sum + encoded(frame)?))
}

fn encoded(frame: &ServerFrame) -> Result<usize, serde_json::Error> {
    let mut counted = Counted(0);
    serde_json::to_writer(&mut counted, frame)?;
    Ok(counted.0)
}

/// Counts what is written to it.
struct Counted(usize);
impl Write for Counted {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
