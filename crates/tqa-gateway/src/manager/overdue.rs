//! Whose turn it is among the sandboxes that a start of the gateway finds past their lifetime with work going
//! (ARCHITECTURE §4.4, reaper rule 1). After a long time away that can be all of them; retired together, every task
//! would lose its sandbox and start a new one in the same minutes. So they go one at a time, oldest first.

use std::collections::VecDeque;
use std::time::Duration;
use tqa_types::ConversationId;

/// How long one turn may keep the next one waiting: its run's whole grace, and as long again for its replacement.
const TURN: Duration = super::idle::LIFETIME_GRACE.saturating_mul(2);

#[derive(Debug, Default)]
pub(super) struct Overdue {
    /// Those whose turn is still to come, oldest first. They work on as if within their lifetime.
    waiting: VecDeque<ConversationId>,
    /// Whose turn it is, and since when by the manager's clock.
    turn: Option<(ConversationId, Duration)>,
}

impl Overdue {
    /// The line of a start, oldest first.
    pub fn line_up(&mut self, oldest_first: impl IntoIterator<Item = ConversationId>) {
        self.waiting = oldest_first.into_iter().collect();
        self.turn = None;
    }

    /// Whether the task's sandbox may reach its lifetime now: it has or had its turn, or never stood in the line.
    pub fn may_go(&mut self, id: &ConversationId, now: Duration) -> bool {
        let over = |(_, since): &(ConversationId, Duration)| now.saturating_sub(*since) >= TURN;
        if self.turn.as_ref().is_none_or(over) {
            self.turn = self.waiting.pop_front().map(|next| (next, now));
        }
        !self.waiting.contains(id)
    }

    /// The task's replacement is up, or it needs none: its turn is over, and it no longer waits for one.
    pub fn done(&mut self, id: &ConversationId) {
        self.waiting.retain(|waiting| waiting != id);
        if self.turn.as_ref().is_some_and(|(turn, _)| turn == id) {
            self.turn = None;
        }
    }

    /// The task's sandbox is gone some other way before its turn came.
    pub fn left(&mut self, id: &ConversationId) {
        self.waiting.retain(|waiting| waiting != id);
    }
}

#[cfg(test)]
mod tests {
    use super::{Overdue, TURN};
    use std::time::Duration;
    use tqa_types::ConversationId;

    fn id(n: u8) -> Result<ConversationId, Box<dyn std::error::Error>> {
        Ok(format!("0195d8c0-0000-7000-8000-0000000000{n:02}").parse()?)
    }

    // TEST: GW-U-271
    /// Oldest first, one at a time: the next when the one before is done, or when its turn has lasted too long. One that
    /// never stood in the line goes at once; one that is gone before its turn is passed over.
    #[test]
    fn gw_u_271_the_overdue_go_one_at_a_time() -> Result<(), Box<dyn std::error::Error>> {
        let (a, b, c, d, idle) = (id(1)?, id(2)?, id(3)?, id(4)?, id(9)?);
        let mut line = Overdue::default();
        assert!(line.may_go(&idle, Duration::ZERO), "an empty line");
        line.line_up([a.clone(), b.clone(), c.clone(), d.clone()]);
        let second = Duration::from_secs(1);
        assert!(!line.may_go(&d, second), "the youngest asks first");
        assert!(line.may_go(&a, second), "the oldest has the turn");
        assert!(!line.may_go(&b, second));
        assert!(line.may_go(&idle, second), "never in the line");
        // Retired, and its replacement not up yet: the next one waits, until the turn has lasted too long.
        line.left(&a);
        assert!(!line.may_go(&b, TURN));
        assert!(line.may_go(&b, TURN + second));
        assert!(!line.may_go(&c, TURN + second));
        // One whose turn is past may still go.
        assert!(line.may_go(&a, TURN + second));
        // Gone before its turn: passed over.
        line.done(&c);
        line.done(&b);
        assert!(line.may_go(&d, TURN + second));
        line.done(&d);
        assert!(line.waiting.is_empty() && line.turn.is_none());
        Ok(())
    }
}
