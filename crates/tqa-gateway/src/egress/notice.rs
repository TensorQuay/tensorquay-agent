//! Denial notices: at most one a minute for one refusal (a task's run, its destination and the reason), from a bounded table.
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use tqa_types::ConversationId;

/// One notice for the same refusal in this window.
pub(super) const NOTICE_WINDOW: Duration = Duration::from_mins(1);
/// Entries kept; older ones are dropped first, so a scan of many hosts cannot grow memory.
const MAX_ENTRIES: usize = 4096;

/// What makes two refusals the same one. The next run's is another: its turn tells it too.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct Refused {
    pub conversation: ConversationId,
    /// The run that was open, if any.
    pub run: Option<String>,
    pub host: String,
    pub port: u16,
    /// Its code (`recent::code`).
    pub reason: &'static str,
}

#[derive(Default)]
pub(super) struct Notices(Mutex<HashMap<Refused, Instant>>);

impl Notices {
    /// Whether a notice for this refusal is due now; records it when it is.
    pub(super) fn due(&self, refused: &Refused, now: Instant) -> bool {
        let Ok(mut sent) = self.0.lock() else {
            return false;
        };
        if sent
            .get(refused)
            .is_some_and(|last| now.duration_since(*last) < NOTICE_WINDOW)
        {
            return false;
        }
        if sent.len() >= MAX_ENTRIES {
            sent.retain(|_, last| now.duration_since(*last) < NOTICE_WINDOW);
            if sent.len() >= MAX_ENTRIES {
                return false;
            }
        }
        sent.insert(refused.clone(), now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{NOTICE_WINDOW, Notices, Refused};
    use std::time::{Duration, Instant};

    #[test]
    fn sec_001_one_denial_notice_per_refusal_per_minute() -> Result<(), Box<dyn std::error::Error>>
    {
        let notices = Notices::default();
        let one = Refused {
            conversation: "one".parse()?,
            run: Some("run-1".to_owned()),
            host: "evil.example".to_owned(),
            port: 443,
            reason: "not_listed",
        };
        let start = Instant::now();
        assert!(notices.due(&one, start));
        let within = (start + NOTICE_WINDOW)
            .checked_sub(Duration::from_millis(1))
            .ok_or("instant underflow")?;
        assert!(!notices.due(&one, within));
        for (other, what) in [
            (
                Refused {
                    port: 80,
                    ..one.clone()
                },
                "another port",
            ),
            (
                Refused {
                    conversation: "two".parse()?,
                    ..one.clone()
                },
                "another conversation",
            ),
            (
                Refused {
                    run: Some("run-2".to_owned()),
                    ..one.clone()
                },
                "the next run",
            ),
            (
                Refused {
                    run: None,
                    ..one.clone()
                },
                "no run",
            ),
            (
                Refused {
                    reason: "disabled",
                    ..one.clone()
                },
                "another reason",
            ),
        ] {
            assert!(notices.due(&other, start), "{what}");
            assert!(!notices.due(&other, within), "{what}, again");
        }
        assert!(notices.due(&one, start + NOTICE_WINDOW));
        Ok(())
    }
}
