//! A task's history from its last summary on (CTX-U-035). The whole of it grew without end, in memory and at each start.
//!
//! It begins with the message that opened the run in which the boundary of the last summary that counts lies. A summary is made
//! inside a run, and a step without its run is no history; and what is counted for each run is counted from its own events, so
//! the run that is open has to be whole. It began there or later. What readers need from before stands in one event,
//! [`HistoryHead`]. A part that the person left out (ADR-0048) goes the same way, wherever it lies: one event stands for it,
//! [`PutAway`]. So it can also be the beginning, and never lies half before it.
use crate::history::{History, first_sequence, sequence};
use std::collections::BTreeMap;
use tqa_types::{
    CompactionSummary, Event, HistoryHead, LeftOutPart, OpenCall, Opening, PutAway, Seq,
    ServerFrame, SummaryInside,
};

/// `frames` from the last summary that counts on, with the head before them, and with one event for each part that is left out;
/// `None` when there is nothing to let go of, or when `frames` are no history that can be read. It reads as the whole does,
/// also with what is journaled after it, and may be cut again. Only the history file can't be made from it
/// ([`crate::recorded_history`]), and a choice that says anything else of what is gone needs the whole
/// ([`crate::needs_the_whole`]).
#[must_use]
pub fn from_summary(frames: &[ServerFrame]) -> Option<Vec<ServerFrame>> {
    from_summary_with(frames, None)
}

/// [`from_summary`] for whoever reads a journal page by page and knows every choice in it, `choices`, the last one in force at
/// its end: `frames` are cut as that one asks, and of a part that isn't read to its end its whole runs are put away.
#[must_use]
pub fn from_summary_with(
    frames: &[ServerFrame],
    choices: Option<&[Vec<LeftOutPart>]>,
) -> Option<Vec<ServerFrame>> {
    let history = History::look(frames, choices).ok()?;
    history.readable().ok()?;
    let later: Vec<&LeftOutPart> = choices.into_iter().flatten().flatten().collect();
    let parts = to_put_away(&history);
    let begin = beginning(&history, &parts);
    let known = |part: &&LeftOutPart| !history.put_away.iter().any(|away| away.part == **part);
    if begin.is_none() && !parts.iter().any(|part| known(&part)) {
        return None;
    }
    let from = begin.unwrap_or(Seq::ZERO);
    let mut cut = Vec::new();
    let mut before = Vec::new();
    let mut parts = parts.into_iter().peekable();
    let mut frames = frames.iter().peekable();
    while let Some(frame) = frames.next() {
        let first = first_sequence(frame);
        let kept = if let Some(part) = parts.next_if(|part| Some(part.from) == first) {
            let mut inside = vec![frame];
            while let Some(next) = frames.next_if(|next| sequence(next) <= Some(part.through)) {
                inside.push(next);
            }
            put_away(&history, part, &inside, &later)?
        } else {
            frame.clone()
        };
        if first.is_some_and(|first| first < from) {
            before.push(kept);
        } else {
            cut.push(kept);
        }
    }
    if let Some(begin) = begin {
        let Some(ServerFrame::Event { ts, .. }) = cut.first() else {
            return None;
        };
        let head = ServerFrame::Event {
            seq: begin.previous()?,
            run_id: None,
            step: None,
            ts: ts.clone(),
            event: Event::HistoryHead(Box::new(gathered(&history, &before, begin, &later)?)),
        };
        cut.insert(0, head);
    }
    Some(cut)
}

/// The events of a history from the newest back, with what a cut one holds of those that are gone in their place: what requests
/// were counted at, how the project was set up, and the last environment. For whoever looks for the newest of a kind; all else
/// that a run looks for lies in its own events.
pub fn newest_first(frames: &[ServerFrame]) -> impl Iterator<Item = &ServerFrame> {
    frames.iter().rev().flat_map(|frame| {
        let (itself, counts, set_up, environments) = match frame {
            ServerFrame::Event {
                event: Event::HistoryHead(head),
                ..
            } => (
                None,
                head.counts.as_slice(),
                head.set_up.as_deref(),
                head.environment
                    .as_deref()
                    .map_or(&[][..], std::slice::from_ref),
            ),
            ServerFrame::Event {
                event: Event::PutAway(away),
                ..
            } => (
                None,
                away.counts.as_slice(),
                away.set_up.as_deref(),
                away.environments.as_slice(),
            ),
            frame => (Some(frame), &[][..], None, &[][..]),
        };
        itself
            .into_iter()
            .chain(counts.iter().rev())
            .chain(set_up)
            .chain(environments.iter().rev())
    })
}

/// The last choice of what is left out of the task, with its event's sequence; `None` when there never was one. A cut history has
/// it, too.
#[must_use]
pub fn last_choice(frames: &[ServerFrame]) -> Option<(Seq, &[LeftOutPart])> {
    frames.iter().rev().find_map(|frame| {
        let ServerFrame::Event { seq, event, .. } = frame else {
            return None;
        };
        let before = match event {
            Event::HistoryLeftOut { parts } => return Some((*seq, parts.as_slice())),
            Event::HistoryHead(head) => head.chosen.as_ref(),
            Event::PutAway(away) => away.chosen.as_ref(),
            _ => None,
        };
        before.map(|(seq, parts)| (*seq, parts.as_slice()))
    })
}

/// How a history that may have been cut stands under a choice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Standing {
    /// Nothing is missing. The last sequence that the summary replaced that counts.
    Whole(Option<Seq>),
    /// It lacks something that the choice needs.
    Lacking,
    /// The journal doesn't bear the choice out, whatever is loaded.
    Unreadable,
}

/// How `frames` stand under the last of `choices`, or, without any, under the last one among them.
///
/// # Errors
/// Rejects inconsistent histories, as [`crate::project`] does.
pub fn standing(
    frames: &[ServerFrame],
    choices: Option<&[Vec<LeftOutPart>]>,
) -> Result<Standing, crate::ProjectionError> {
    let history = History::look(frames, choices)?;
    Ok(match history.readable() {
        Ok(()) => Standing::Whole(history.compacted.map(|made| made.through)),
        Err(crate::ProjectionError::NotAlone { .. }) => Standing::Lacking,
        Err(_) => Standing::Unreadable,
    })
}

/// The event of the summary that counts.
///
/// # Errors
/// Rejects inconsistent histories, as [`crate::project`] does.
pub fn summary_that_counts(frames: &[ServerFrame]) -> Result<Option<Seq>, crate::ProjectionError> {
    Ok(History::look(frames, None)?.compacted.map(|made| made.seq))
}

/// The summary with the event `seq`, also one that stands in a part that is put away.
pub fn summary_mut(frames: &mut [ServerFrame], seq: Seq) -> Option<&mut CompactionSummary> {
    frames.iter_mut().rev().find_map(|frame| match frame {
        ServerFrame::Event {
            event: Event::PutAway(away),
            ..
        } => away
            .summaries
            .iter_mut()
            .find_map(|inside| summary_of(&mut inside.event, seq)),
        frame => summary_of(frame, seq),
    })
}
fn summary_of(frame: &mut ServerFrame, wanted: Seq) -> Option<&mut CompactionSummary> {
    match frame {
        ServerFrame::Event {
            seq,
            event: Event::Compaction { summary, .. },
            ..
        } if *seq == wanted => Some(summary),
        _ => None,
    }
}

/// The left-out parts that one event can stand for, those that have one already among them. Of one that isn't read to its end,
/// or has a call that is still to be closed (whoever closes it reads its events): as far as the last whole run before. Never one
/// that begins inside a run, as the rest of that run would lose its end.
fn to_put_away(history: &History) -> Vec<LeftOutPart> {
    let here = |part: &&LeftOutPart| {
        history
            .head
            .as_ref()
            .is_none_or(|head| part.from >= head.begin)
            && !history
                .runs
                .iter()
                .any(|run| run.started < part.from && run.end.is_none_or(|end| end >= part.from))
    };
    // Only the last run can have one.
    let open = history
        .steps
        .iter()
        .find(|step| !step.dangling().is_empty())
        .map(|step| step.first_seq);
    let whole = |part: &LeftOutPart| {
        let open = open.filter(|open| part.from <= *open && *open <= part.through);
        // A choice that is known before it is read may be one that no reader follows.
        let split = history
            .runs
            .iter()
            .any(|run| run.is_split_after(part.through));
        if open.is_none() && !split && part.through <= history.last_seq {
            return Some(*part);
        }
        let away = history.put_away.iter().map(|away| away.part);
        let away = away.filter(|away| away.from == part.from);
        let runs = history.runs.iter().filter(|run| run.begin >= part.from);
        let ends = runs.filter_map(|run| run.end);
        let through = ends
            .filter(|end| *end <= part.through && open.is_none_or(|open| *end < open))
            .chain(away.map(|away| away.through))
            .max()?;
        Some(LeftOutPart {
            from: part.from,
            through,
        })
    };
    history
        .left_out
        .iter()
        .filter(here)
        .filter_map(whole)
        .collect()
}

/// Where the cut begins: with the message of the last run that had begun when the kept part begins, right behind the summary's
/// boundary, or with a left-out part that is put away and lies there. `None` when nothing that a request shows lies before it.
fn beginning(history: &History, parts: &[LeftOutPart]) -> Option<Seq> {
    let through = history.compacted.as_ref()?.through;
    let reach = through.next()?;
    let runs = history.runs.iter().filter(|run| run.started <= reach);
    let away = parts.iter().filter(|part| part.from <= through);
    let begin = runs
        .map(|run| run.begin)
        .chain(away.map(|part| part.from))
        .max()?;
    let begin = match history
        .left_out
        .iter()
        .find(|part| part.from <= begin && begin <= part.through)
    {
        Some(part) if parts.iter().any(|away| away.from == part.from) => part.from,
        Some(_) => return None,
        None => begin,
    };
    let first = history.users_in().next();
    let shown = first.is_some_and(|first| history.starts[first].0 < begin)
        || history.left_out.iter().any(|part| part.from < begin);
    (shown || history.head.is_some()).then_some(begin)
}

/// What stays of `part`, whose events are `inside`: the first may stand for the beginning of it.
fn put_away(
    history: &History,
    part: LeftOutPart,
    inside: &[&ServerFrame],
    later: &[&LeftOutPart],
) -> Option<ServerFrame> {
    let mut away = PutAway {
        part,
        sources: Vec::new(),
        command: false,
        chosen: None,
        summaries: Vec::new(),
        environments: Vec::new(),
        set_up: None,
        counts: Vec::new(),
        open: Vec::new(),
        ends: Vec::new(),
    };
    let mut counts = Counts::default();
    let mut last = None;
    for frame in inside {
        let ServerFrame::Event { seq, ts, event, .. } = frame else {
            continue;
        };
        last = Some(ts);
        match event {
            Event::PutAway(before) => {
                away.chosen.clone_from(&before.chosen);
                away.summaries.clone_from(&before.summaries);
                away.environments.clone_from(&before.environments);
                away.open.clone_from(&before.open);
                away.set_up.clone_from(&before.set_up);
                before.counts.iter().for_each(|count| counts.take(count));
            }
            Event::HistoryLeftOut { .. } => {
                let choice = history.choices.iter().find(|(at, _)| at == seq);
                away.chosen = choice.cloned();
            }
            Event::Compaction { .. } => {
                // One that the reader passed over isn't among them.
                let read = history.summaries.iter().find(|summary| summary.seq == *seq);
                let read = read.filter(|summary| history.tells_nothing_of(summary, &part));
                away.summaries.extend(read.map(|summary| SummaryInside {
                    event: (*frame).clone(),
                    left_out: summary.left_out.clone(),
                }));
            }
            Event::ToolResult { call_id, .. } => away.open.retain(|open| open.call_id != *call_id),
            Event::EnvironmentChanged { .. } => away.environments.push((*frame).clone()),
            Event::WorkspaceClone { .. } => away.set_up = Some(Box::new((*frame).clone())),
            Event::Usage { .. } => counts.take(frame),
            _ => {}
        }
    }
    away.counts = counts.kept();
    (away.sources, away.command) = history.sources(&part);
    away.open.extend(open(history, part));
    away.ends = ends(history, part, later);
    Some(ServerFrame::Event {
        seq: part.through,
        run_id: None,
        step: None,
        ts: last?.clone(),
        event: Event::PutAway(Box::new(away)),
    })
}

/// The calls in `part` whose results came behind it.
fn open(history: &History, part: LeftOutPart) -> Vec<OpenCall> {
    let mut open = Vec::new();
    for step in &history.steps {
        let inside = part.from <= step.first_seq && step.first_seq <= part.through;
        let Some(attempt) = step.attempts.last().filter(|last| inside && last.complete) else {
            continue;
        };
        let answered = |seq: Seq| seq <= part.through;
        let calls = attempt
            .calls
            .iter()
            .filter(|call| !call.result.as_ref().is_some_and(|(seq, _)| answered(*seq)));
        open.extend(calls.map(|call| OpenCall {
            run_id: step.run_id.clone(),
            step: step.number,
            call_id: call.record.call_id.clone(),
        }));
    }
    open
}

/// For the parts of every choice that end in `gone`, and for its own end: from the last turn's start to the last event before
/// the next turn.
fn ends(history: &History, gone: LeftOutPart, later: &[&LeftOutPart]) -> Vec<(Seq, Seq)> {
    let chosen = history.choices.iter().flat_map(|(_, parts)| parts);
    let made = history.summaries.iter().flat_map(|made| &made.left_out);
    let parts = chosen.chain(made).chain(later.iter().copied());
    let mut ends: Vec<(Seq, Seq)> = parts
        .map(|part| part.through)
        .chain([gone.through])
        .filter(|through| gone.from <= *through && *through <= gone.through)
        .filter_map(|through| {
            let end = history.end_of(through).min(gone.through);
            Some((history.last_turn(through)?, end))
        })
        .collect();
    ends.sort_unstable();
    ends.dedup();
    ends
}

/// What every request shows of the turns before `begin`, all of which the summary replaced but the first message that is in.
fn opening(history: &History, begin: Seq) -> Vec<Opening> {
    let head = history.head.as_ref();
    let mut opening = head.map_or_else(Vec::new, |head| head.opening.clone());
    let first = history.users_in().next();
    let line = |part: &LeftOutPart| Opening::Line(history.seam(part));
    let mut parts = history
        .left_out
        .iter()
        .filter(|part| part.from < begin && head.is_none_or(|head| part.from >= head.begin))
        .peekable();
    let opened = head.is_some_and(|head| head.first_message.is_some());
    for (index, (start, _)) in history.starts.iter().enumerate().skip(usize::from(opened)) {
        if *start >= begin {
            break;
        }
        while let Some(part) = parts.next_if(|part| part.through < *start) {
            opening.push(line(part));
        }
        if !history.is_in(index) {
            continue;
        }
        if Some(index) == first {
            opening.push(Opening::FirstMessage);
        } else if !opening.contains(&Opening::Summary) {
            opening.push(Opening::Summary);
        }
    }
    opening.extend(parts.map(line));
    opening
}

/// What is needed of `before`, which may itself begin with a head, by what begins at `begin`.
fn gathered(
    history: &History,
    before: &[ServerFrame],
    begin: Seq,
    later: &[&LeftOutPart],
) -> Option<HistoryHead> {
    let mut counts = Counts::default();
    for frame in before {
        let held = match frame {
            ServerFrame::Event {
                event: Event::HistoryHead(head),
                ..
            } => head.counts.as_slice(),
            ServerFrame::Event {
                event: Event::PutAway(away),
                ..
            } => away.counts.as_slice(),
            frame => std::slice::from_ref(frame),
        };
        for count in held {
            counts.take(count);
        }
    }
    let newest = |wanted: fn(&Event) -> bool| {
        newest_first(before)
            .find(|frame| matches!(frame, ServerFrame::Event { event, .. } if wanted(event)))
            .map(|frame| Box::new(frame.clone()))
    };
    let first = history
        .users_in()
        .next()
        .map(|index| history.starts[index].0)
        .filter(|first| *first < begin);
    let first_message = first.and_then(|first| {
        before.iter().find_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::HistoryHead(head),
                ..
            } => head.first_message.clone(),
            frame => (sequence(frame) == Some(first)).then(|| frame.clone()),
        })
    });
    let chosen = history.choices.iter().rfind(|(seq, _)| *seq < begin);
    let chosen = chosen.cloned();
    let in_force = chosen.as_ref().map_or(&[][..], |(_, parts)| parts);
    Some(HistoryHead {
        begin,
        summary: history.compacted.as_ref()?.through,
        summarised_before: history.counted_at(begin, in_force),
        first_message,
        first_message_filed: history.filed_at(begin),
        opening: opening(history, begin),
        left_out: history
            .left_out
            .iter()
            .filter(|part| part.from < begin)
            .copied()
            .collect(),
        environment: newest(|event| matches!(event, Event::EnvironmentChanged { .. })),
        set_up: newest(|event| matches!(event, Event::WorkspaceClone { .. })),
        notes: crate::projection::notes_in(history, |index| history.starts[index].0 < begin),
        counts: counts.kept(),
        ends: ends(
            history,
            LeftOutPart {
                from: Seq::from(1),
                through: begin.previous()?,
            },
            later,
        ),
        chosen,
    })
}

/// Of so many routes at most, those counted last, the counts are kept: a task is rarely on more than a few.
const COUNTED_ROUTES: usize = 16;

/// What requests were counted at, for each route: what [`HistoryHead::counts`] keeps of it.
#[derive(Default)]
struct Counts<'a>(BTreeMap<&'a str, Counted<'a>>);

struct Counted<'a> {
    newest: (Seq, &'a ServerFrame),
    /// The newest one without images, when the newest of all had some.
    without_images: Option<(Seq, &'a ServerFrame)>,
}

impl<'a> Counts<'a> {
    /// Takes the next count; one that says nothing, zero or without its request's estimate, is passed over.
    fn take(&mut self, frame: &'a ServerFrame) {
        let ServerFrame::Event {
            seq,
            event:
                Event::Usage {
                    prompt_tokens: 1..,
                    estimated_input: Some(1..),
                    estimated_images,
                    estimated_route: Some(route),
                    ..
                },
            ..
        } = frame
        else {
            return;
        };
        let newest = (*seq, frame);
        let images = estimated_images.is_some_and(|images| images > 0);
        let without_images = self.0.remove(route.as_str()).and_then(|before| {
            let had_images = matches!(
                before.newest.1,
                ServerFrame::Event {
                    event: Event::Usage {
                        estimated_images: Some(1..),
                        ..
                    },
                    ..
                }
            );
            if had_images {
                before.without_images
            } else {
                Some(before.newest)
            }
        });
        let counted = Counted {
            newest,
            without_images: without_images.filter(|_| images),
        };
        self.0.insert(route, counted);
    }

    fn kept(self) -> Vec<ServerFrame> {
        let mut routes: Vec<Counted<'_>> = self.0.into_values().collect();
        routes.sort_unstable_by_key(|counted| std::cmp::Reverse(counted.newest.0));
        routes.truncate(COUNTED_ROUTES);
        let mut kept: Vec<_> = routes
            .into_iter()
            .flat_map(|counted| [counted.without_images, Some(counted.newest)])
            .flatten()
            .collect();
        kept.sort_unstable_by_key(|(seq, _)| *seq);
        kept.into_iter().map(|(_, frame)| frame.clone()).collect()
    }
}
