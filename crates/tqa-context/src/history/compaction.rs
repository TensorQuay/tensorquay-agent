//! Validation of a `compaction` event against the history it summarises.
use super::{Compacted, Entry, Envelope, History, invalid};
use crate::ProjectionError;
use tqa_types::{CompactionSummary, Seq};

impl History {
    /// Accepts a compaction only between steps of the active run, at an entry boundary that
    /// splits no step, and strictly after any earlier compaction.
    pub(super) fn compact(
        &mut self,
        through: Seq,
        summary: &CompactionSummary,
        first_message_filed: bool,
        envelope: Envelope<'_>,
    ) -> Result<(), ProjectionError> {
        let reject = |reason| Err(invalid(envelope.seq, reason));
        if self.active.is_none() || envelope.run != self.active.as_ref() {
            return reject("compaction outside its active run");
        }
        // Between attempts (no model response yet) is allowed: a route switch re-checks the window
        // there. Once a response is recorded, its tool phase must finish first.
        if self.current.is_some_and(|index| {
            let step = &self.steps[index];
            !step.completed && step.attempts.last().is_some_and(|attempt| attempt.complete)
        }) {
            return reject("compaction inside an unfinished step");
        }
        // Only the one that counts: a choice since may have put a later one out of use (CTX-U-026). In a cut history it may
        // lie before the beginning.
        let last = self.counted_at(envelope.seq, &self.left_out);
        // 18.6.3 could journal one that ends where the last one ended. It replaced no turn, so it is passed over, and what it
        // says is filed is filed by the next one (CTX-U-038).
        if last == Some(through) {
            return Ok(());
        }
        if through >= envelope.seq
            || last.is_some_and(|last| through <= last)
            || through == Seq::ZERO
        {
            return reject("compaction boundary out of order");
        }
        // An earlier summary of the run at the beginning may end before it, and one in a part that is still being read may end in
        // what was put away of it: its boundary is no turn of this history.
        let gone = |seq: Option<Seq>| seq.is_some_and(|seq| self.is_gone(seq));
        if !gone(Some(through))
            && !gone(through.next())
            && !self.starts.iter().any(|(_, before)| *before == through)
        {
            return reject("compaction boundary is not a turn boundary");
        }
        if self
            .steps
            .iter()
            .any(|step| step.first_seq <= through && step.last_seq > through)
        {
            return reject("compaction boundary splits a step");
        }
        if summary.validate().is_err() {
            return reject("compaction summary out of bounds");
        }
        let current_user = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::User(_)));
        self.summaries.push(Compacted {
            seq: envelope.seq,
            through,
            summary: summary.clone(),
            current_user,
            first_message_filed,
            left_out: self.left_out.clone(),
        });
        Ok(())
    }
}
