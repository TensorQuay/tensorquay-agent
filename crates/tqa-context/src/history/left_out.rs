//! What a person left out of their task (ADR-0048): which entries are in, which summary counts, and the line that stands
//! where the person went back to.
use super::{Call, Compacted, Entry, Envelope, History, Run, invalid};
use crate::{ProjectionError, Role};
use tqa_types::{LeftOutPart, RunFailure, Seq, validate_left_out};

const SEAM: &str = "The person went back to this point. Files may have changed since: before you change one, look at it as it is now.";
const COMMAND: &str = "what a command printed";
/// The longest name the line quotes, in characters, and the most names.
const MAX_NAME_CHARS: usize = 200;
const MAX_NAMES: usize = 10;

fn holds(part: &LeftOutPart, seq: Seq) -> bool {
    part.from <= seq && seq <= part.through
}

impl History {
    /// Takes the person's newest choice, which replaces the one before it. A list that this history doesn't bear out is
    /// kept as an error for whoever reads the messages: which run is open doesn't hang on it, so the runtime can still
    /// come up and say why nothing is sent.
    pub(super) fn choose(&mut self, parts: &[LeftOutPart], envelope: Envelope<'_>) {
        let refused = self.refuse(parts, envelope);
        self.left_out = if refused.is_some() {
            Vec::new()
        } else {
            parts.to_vec()
        };
        self.unreadable = refused.map(|reason| invalid(envelope.seq, reason));
        self.choices.push((envelope.seq, self.left_out.clone()));
    }
    fn refuse(&self, parts: &[LeftOutPart], envelope: Envelope<'_>) -> Option<&'static str> {
        if validate_left_out(parts).is_err() {
            return Some("impossible list of left-out parts");
        }
        if self.active.is_some() {
            return Some("a choice of what is left out inside a run");
        }
        parts.iter().find_map(|part| {
            let message = self
                .starts
                .binary_search_by_key(&part.from, |(start, _)| *start)
                .is_ok_and(|index| matches!(self.entries[index], Entry::User(_)));
            if part.through >= envelope.seq {
                Some("a left-out part reaches past the choice")
            } else if !message && !self.is_gone(part.from) {
                Some("a left-out part doesn't begin at a message")
            } else if self.runs.iter().any(|run| run.is_split_after(part.through)) {
                Some("a left-out part ends inside a run")
            } else {
                None
            }
        })
    }
    /// The choice was read, or why it can't be.
    ///
    /// # Errors
    /// Names the event whose list this history doesn't bear out.
    pub(crate) fn readable(&self) -> Result<(), ProjectionError> {
        self.unreadable.clone().map_or(Ok(()), Err)
    }
    /// Whether the model gets this entry. A changed environment is always in: the agent has to know where it runs.
    pub(crate) fn is_in(&self, index: usize) -> bool {
        self.is_in_after(&self.left_out, index)
    }
    fn is_in_after(&self, parts: &[LeftOutPart], index: usize) -> bool {
        self.is_system(index) || !parts.iter().any(|part| holds(part, self.starts[index].0))
    }
    /// The person's messages that are in, by entry.
    pub(crate) fn users_in(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.entries.len())
            .filter(|&index| matches!(self.entries[index], Entry::User(_)) && self.is_in(index))
    }
    /// Whether the summary was made from exactly what `now` leaves in.
    fn fits(&self, summary: &Compacted, now: &[LeftOutPart]) -> bool {
        self.agree(&summary.left_out, now, summary.through)
            && (0..self.entries.len())
                .take_while(|&index| self.starts[index].0 <= summary.through)
                .all(|index| {
                    self.is_in_after(&summary.left_out, index) == self.is_in_after(now, index)
                })
    }
    /// Whether the summary was made without any turn of `part`, so that it can count while that is left out.
    pub(crate) fn tells_nothing_of(&self, summary: &Compacted, part: &LeftOutPart) -> bool {
        let whole = [*part];
        let entries = (0..self.entries.len()).filter(|&index| holds(part, self.starts[index].0));
        let mut entries = entries.take_while(|&index| self.starts[index].0 <= summary.through);
        let mut gone = self.gone().filter(|gone| gone.from == part.from);
        entries.all(|index| {
            self.is_in_after(&summary.left_out, index) == self.is_in_after(&whole, index)
        }) && gone.all(|gone| {
            let end = gone.through.min(summary.through);
            self.stretches(&summary.left_out, gone.from, end)
                == self.stretches(&whole, gone.from, end)
        })
    }
    /// What isn't here, as stretches: what lies before the beginning, and the parts that are put away.
    fn gone(&self) -> impl Iterator<Item = LeftOutPart> + '_ {
        let front = self.head.as_ref().and_then(|head| {
            Some(LeftOutPart {
                from: Seq::from(1),
                through: head.begin.previous()?,
            })
        });
        front
            .into_iter()
            .chain(self.put_away.iter().map(|away| away.part))
    }
    pub(super) fn is_gone(&self, seq: Seq) -> bool {
        self.gone().any(|part| holds(&part, seq))
    }
    /// Whether two choices leave out the same turns of what isn't here, as far as `through`.
    fn agree(&self, one: &[LeftOutPart], other: &[LeftOutPart], through: Seq) -> bool {
        one == other
            || self.gone().all(|gone| {
                let end = gone.through.min(through);
                self.stretches(one, gone.from, end) == self.stretches(other, gone.from, end)
            })
    }
    /// What `parts` leave out from `from` through `through`, each up to the next turn, and those that touch as one.
    fn stretches(&self, parts: &[LeftOutPart], from: Seq, through: Seq) -> Vec<(Seq, Seq)> {
        let mut found: Vec<(Seq, Seq)> = Vec::new();
        for part in parts {
            let (begin, end) = (part.from.max(from), self.end_of(part.through).min(through));
            if begin > end {
                continue;
            }
            match found.last_mut() {
                Some(last) if last.1.next().is_none_or(|next| next >= begin) => last.1 = end,
                _ => found.push((begin, end)),
            }
        }
        found
    }
    fn known_end(&self, through: Seq) -> Option<(Seq, Seq)> {
        let ends = self.head.iter().map(|head| &head.ends);
        let mut ends = ends
            .chain(self.put_away.iter().map(|away| &away.ends))
            .flatten();
        ends.find(|(turn, end)| *turn <= through && through <= *end)
            .copied()
    }
    /// The start of the last turn that a part with the end `through` leaves out; `None` when that isn't known any more.
    pub(crate) fn last_turn(&self, through: Seq) -> Option<Seq> {
        if self.is_gone(through) {
            return self.known_end(through).map(|(turn, _)| turn);
        }
        let behind = self.starts.partition_point(|(start, _)| *start <= through);
        let turn = (0..behind).rfind(|&index| !self.is_system(index));
        let turn = turn.map(|index| self.starts[index].0);
        let gone = self.gone().filter(|gone| gone.through < through);
        turn.into_iter()
            .chain(gone.filter_map(|gone| gone.through.next()))
            .max()
    }
    /// The last event before the next turn behind `through`. Of a turn that isn't here, only as far as it was kept.
    pub(crate) fn end_of(&self, through: Seq) -> Seq {
        let gone = self.gone().find(|gone| holds(gone, through));
        let mut from = through;
        if let Some(gone) = gone {
            match self.known_end(through) {
                Some((_, end)) if end < gone.through => return end,
                None if through < gone.through => return through,
                _ => from = gone.through,
            }
        }
        let next = self.starts.partition_point(|(start, _)| *start <= from);
        (next..self.entries.len())
            .find(|&index| !self.is_system(index))
            .and_then(|index| self.starts[index].0.previous())
            // A part that is put away begins with a turn, too.
            .into_iter()
            .chain(
                self.put_away
                    .iter()
                    .filter(|away| away.part.from > from)
                    .filter_map(|away| away.part.from.previous()),
            )
            .min()
            .unwrap_or_else(|| Seq::from(u64::MAX))
    }
    fn is_system(&self, index: usize) -> bool {
        matches!(&self.entries[index], Entry::Notice(notice) if notice.role == Role::System)
    }
    /// The summary that counts: of those made from exactly what is in now the one that reaches furthest, by its place in
    /// `summaries`. The newest may reach less far, when it was made while a part was left out that is back now.
    fn counting(&self) -> Option<usize> {
        // Of two that end alike the older one counts, as when nothing is left out (CTX-U-038): the last of the greatest is found.
        let fitting = self.summaries.iter().enumerate().rev();
        let fitting = fitting.filter(|(_, summary)| self.fits(summary, &self.left_out));
        fitting
            .max_by_key(|(_, summary)| summary.through)
            .map(|(index, _)| index)
    }
    /// Where the summary had ended that counted with the choice `chosen` when the event `at` came.
    pub(crate) fn counted_at(&self, at: Seq, chosen: &[LeftOutPart]) -> Option<Seq> {
        let made = self.summaries.iter();
        let made = made.filter(|summary| summary.seq < at && self.fits(summary, chosen));
        let before = self.head.as_ref().and_then(|head| {
            let then = head.chosen.as_ref().map_or(&[][..], |(_, parts)| parts);
            head.summarised_before
                .filter(|_| self.agree(then, chosen, head.begin))
        });
        made.map(|summary| summary.through).chain(before).max()
    }
    /// Whether a summary that counts, made before `begin`, has filed the long first message.
    pub(crate) fn filed_at(&self, begin: Seq) -> bool {
        self.filed_before
            || self.summaries.iter().any(|summary| {
                summary.first_message_filed
                    && summary.seq < begin
                    && self.fits(summary, &self.left_out)
            })
    }
    /// Once everything is read: the summary that counts, whether one that fits has filed the long first message, and whether
    /// this history holds all that the choice needs. `later`: every choice of the journal, when it isn't read to its end.
    pub(super) fn settle(&mut self, later: Option<&[Vec<LeftOutPart>]>) {
        if let Some(later) = later {
            self.left_out = later.last().cloned().unwrap_or_default();
            self.unreadable = None;
        }
        self.compacted = self.counting().map(|index| self.summaries[index].clone());
        self.first_message_filed = self.filed_at(Seq::from(u64::MAX));
        if self.unreadable.is_none() && !self.is_alone() {
            self.unreadable = Some(ProjectionError::NotAlone { seq: self.last_seq });
        }
    }
    /// Whether the choice says of all that isn't here just what it said when that was let go. A part may reach further than what
    /// was put away of it: the rest is here.
    fn is_alone(&self) -> bool {
        // Which summary counts hangs on what each was made from, and a choice made since the cut may name an end in what is gone.
        let known = |part: &LeftOutPart| {
            !self.is_gone(part.through) || self.known_end(part.through).is_some()
        };
        let mut made = self.summaries.iter().flat_map(|made| &made.left_out);
        made.all(known)
            && self.put_away.iter().all(|away| {
                let (from, through) = (away.part.from, away.part.through);
                self.left_out
                    .iter()
                    .any(|part| part.from == from && part.through >= through)
            })
            && self.head.as_ref().is_none_or(|head| {
                let before = self.left_out.iter().filter(|part| part.from < head.begin);
                // One made in the run at the beginning may count again though it kept turns that lie before it.
                let reaches =
                    |made: &Compacted| made.through.next().is_some_and(|next| next >= head.begin);
                before.eq(&head.left_out) && self.compacted.as_ref().is_some_and(reaches)
            })
    }
    /// Whether a run that is in has ended since the first message that is in: its own, or one after it.
    pub(crate) fn first_run_ended(&self) -> bool {
        self.ended_before
            || self.users_in().next().is_some_and(|first| {
                self.runs.iter().any(|run| {
                    run.end.is_some()
                        && run.begin >= self.starts[first].0
                        && !self.left_out.iter().any(|part| holds(part, run.begin))
                })
            })
    }
    /// Every summary that was made from exactly what is in now, in the order they were made.
    pub(crate) fn fitting(&self) -> impl Iterator<Item = &Compacted> {
        self.summaries
            .iter()
            .filter(|summary| self.fits(summary, &self.left_out))
    }
    /// What came in after the last request that the provider accepted, of the runs in `part` whose content it refused: the names
    /// of files and pages, and whether a command printed something. Nothing else of the part.
    pub(crate) fn sources(&self, part: &LeftOutPart) -> (Vec<String>, bool) {
        let away = self
            .put_away
            .iter()
            .find(|away| away.part.from == part.from);
        let (mut names, mut command) = away.map_or_else(Default::default, |away| {
            (away.sources.clone(), away.command)
        });
        let refused = self.runs.iter().filter(|run| {
            run.failure == Some(RunFailure::Refused)
                && holds(part, run.begin)
                && run.end.is_some_and(|end| holds(part, end))
        });
        let calls: Vec<&Call> = refused.flat_map(|run| self.last_results(run)).collect();
        command |= calls.iter().any(|call| call.record.name == "shell");
        for name in calls.into_iter().filter_map(source) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        (names, command)
    }
    /// The line where the person went back to, after `part`.
    pub(crate) fn seam(&self, part: &LeftOutPart) -> String {
        let (mut names, command) = self.sources(part);
        if names.len() > MAX_NAMES {
            let more = names.len() - MAX_NAMES;
            names.truncate(MAX_NAMES);
            names.push(format!("{more} more"));
        }
        // Never a command's own text: it is often written with the very words that were refused.
        names.extend(command.then(|| COMMAND.to_owned()));
        let listed = match names.as_slice() {
            [] => return SEAM.into(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        format!("{SEAM} Don't read again unless the person asks for it: {listed}.")
    }
    /// The calls whose results came in with the run's last whole step: what its next request, the refused one, added.
    fn last_results(&self, run: &Run) -> impl Iterator<Item = &Call> {
        self.steps
            .iter()
            .rfind(|step| step.run_id == run.id && step.completed)
            .and_then(|step| step.attempts.last())
            .into_iter()
            .flat_map(|attempt| &attempt.calls)
            .filter(|call| !call.failed)
    }
}

impl Run {
    /// Whether the run, with the message it answers, has events on both sides of `seq`.
    pub(crate) fn is_split_after(&self, seq: Seq) -> bool {
        self.begin <= seq && self.end.is_none_or(|end| seq < end)
    }
}

/// The file or web page a call read, quoted on one line: a name is data and can't write a line of its own.
fn source(call: &Call) -> Option<String> {
    let arguments: serde_json::Value = serde_json::from_str(&call.record.arguments).ok()?;
    let name = match call.record.name.as_str() {
        "read_file" => arguments["path"].as_str()?.to_owned(),
        "fetch_url" => address(arguments["url"].as_str()?),
        _ => return None,
    };
    let mut cut: String = name.chars().take(MAX_NAME_CHARS).collect();
    if cut.len() < name.len() {
        cut.push('…');
    }
    serde_json::to_string(&cut).ok()
}

/// A page's address without its query, its fragment and any name and password.
fn address(url: &str) -> String {
    let page = url.split(['?', '#']).next().unwrap_or_default();
    let Some((scheme, rest)) = page.split_once("://") else {
        return page.to_owned();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit('@').next().unwrap_or_default();
    format!("{scheme}://{host}{path}")
}
