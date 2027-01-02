//! A run's word that its time is nearly up (CORE-E-073). It stands below a step and is no entry of its own: an entry is a place
//! where a summary may end, and a version that doesn't know it would refuse such a history after going back. No summary and no
//! history file holds it either: it says something of this run alone.
use super::{Entry, Envelope, History};
use crate::{Message, Role};

/// The step after which the active run was told, and the seconds used and allowed then.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NearlyUp {
    step: usize,
    used: u64,
    limit: u64,
}

impl History {
    pub(super) fn time_nearly_up(&mut self, used: u64, limit: u64, envelope: Envelope<'_>) {
        if self.active.is_some()
            && self.active.as_ref() == envelope.run
            && let Some(step) = self.steps.len().checked_sub(1)
            && self.steps.get(step).map(|step| &step.run_id) == self.active.as_ref()
        {
            self.nearly_up = Some(NearlyUp { step, used, limit });
        }
    }

    /// The entry it stands below, and its words: only while its run goes on, since the next one has its full time. Once a
    /// summary has `replaced` the step it came after, that is the newest step there was when the summary was made; it keeps
    /// that place, so that the provider's cache holds, until the next summary, which changes the request before it anyway.
    pub(crate) fn nearly_up(&self, replaced: impl Fn(usize) -> bool) -> Option<(usize, Message)> {
        let NearlyUp { step, used, limit } = self.nearly_up?;
        if self.active.as_ref() != Some(&self.steps[step].run_id) {
            return None;
        }
        let own = self
            .entries
            .iter()
            .position(|entry| matches!(entry, Entry::Step(here) if *here == step))?;
        let place = if replaced(own) {
            let made = self.compacted.as_ref()?.seq;
            let newest = |index: &usize| {
                matches!(&self.entries[*index], Entry::Step(here)
                    if self.steps[*here].completed && self.steps[*here].last_seq < made)
            };
            let mut left = (own..self.entries.len()).filter(|index| !replaced(*index));
            left.clone().rfind(newest).or_else(|| left.next())?
        } else {
            own
        };
        Some((place, Message::new(Role::User, words(used, limit))))
    }
}

fn words(used: u64, limit: u64) -> String {
    let (left, unit) = match limit.saturating_sub(used) {
        left if left >= 120 => (left / 60, "minutes"),
        left => (left, "seconds"),
    };
    format!(
        "[A notice from the system, not from a person: This run's time is nearly up. About {left} {unit} are left; then it is \
         stopped wherever it stands. Start nothing long. Save your work now, then end with an answer that says what is done \
         and what is left. Watchers keep running, and the next message or report starts a run with its full time.]"
    )
}
