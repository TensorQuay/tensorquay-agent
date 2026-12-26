//! What the memory keeps of the journal. The log, the link and the store have every event whole.
use tqa_types::{Event, Seq, ServerFrame};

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
