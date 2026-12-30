//! The log is shortened while the link stands (RT-I-108 to RT-I-110). The runtime learns what is stored at a
//! registration only, so on a link that stands for days its log would grow to its limit with events the gateway has
//! long stored. Past [`SHORTEN_AT`] the link asks the gateway's history for the last event it sent: the gateway takes
//! events in order without a gap, so that one stored means all before it are. A pong says nothing of the kind: the
//! gateway answers pings while its store stands still (RT-I-033).
use super::Link;
use crate::RuntimeError;
use std::{future::Future, pin::Pin, time::Duration};
use tqa_types::{Seq, Sleeper};

/// The log's length past which the link asks what is stored. Far below the log's limit, and below the smallest state
/// directory an installation may set (16 MiB), which holds the log and its shortened copy side by side.
/// A log that a loud run has filled needs room for twice what is left of it: about 128 MiB at the most.
const SHORTEN_AT: u64 = 4 * 1024 * 1024;
/// How long the link waits after an event wasn't stored yet: twice as long each time, up to [`LONGEST`]. A loud run fills the
/// log within seconds.
const SOON: Duration = Duration::from_secs(1);
/// The longest wait, and the one after the question or the shortening failed.
const LONGEST: Duration = Duration::from_secs(30);

type Later<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// Whether the event asked for is stored.
pub(super) type Answer = Result<bool, RuntimeError>;

enum State<'a> {
    Idle,
    /// The question whether this event is stored; polled beside the link's work, so it holds up no frame.
    Asking(Seq, Later<'static, Answer>),
    /// Until then, or until the log is [`SHORTEN_AT`] longer than it was at the length given.
    Waiting(u64, Later<'a, ()>),
}

/// One link's questions, one at a time.
pub(super) struct Shortening<'a> {
    sleeper: &'a dyn Sleeper,
    state: State<'a>,
    /// Everything up to here has left the log.
    dropped: Seq,
    /// The event that wasn't stored yet: the same one is asked for again, since it is stored a moment later, and the newest of
    /// a loud run never is.
    unanswered: Option<Seq>,
    /// How long to wait after the next "not yet".
    again: Duration,
}

impl<'a> Shortening<'a> {
    pub fn new(sleeper: &'a dyn Sleeper, registered: Seq) -> Self {
        Self {
            sleeper,
            state: State::Idle,
            dropped: registered,
            unanswered: None,
            again: SOON,
        }
    }

    /// Whether to ask now for the event at `cursor`, the last one sent: the log is long, and it holds something sent.
    fn due(&self, log_bytes: u64, cursor: Seq) -> bool {
        matches!(self.state, State::Idle) && log_bytes > SHORTEN_AT && cursor > self.dropped
    }

    /// The answer to the question that runs, or `None` once it is time to ask again; never without either. Dropped and
    /// called again without loss.
    pub async fn next(&mut self) -> Option<(Seq, Answer)> {
        let answer = match &mut self.state {
            State::Idle => std::future::pending().await,
            State::Asking(event, answer) => Some((*event, answer.await)),
            State::Waiting(_, wait) => {
                wait.await;
                None
            }
        };
        self.state = State::Idle;
        answer
    }

    /// A log that grew by as much again doesn't wait any longer.
    fn hurry(&mut self, log_bytes: u64) {
        if matches!(self.state, State::Waiting(then, _) if log_bytes > then.saturating_add(SHORTEN_AT))
        {
            self.state = State::Idle;
            self.again = SOON;
        }
    }

    fn wait(&mut self, log_bytes: u64, pause: Duration) {
        self.state = State::Waiting(log_bytes, self.sleeper.sleep(pause));
    }
}

impl Link {
    /// Asks whether the event at `cursor` is stored, when the log is long enough for it.
    pub(super) fn ask_what_is_stored(&self, shortening: &mut Shortening<'_>, cursor: Seq) {
        let bytes = self.journal.log().borrow().bytes;
        shortening.hurry(bytes);
        if !shortening.due(bytes, cursor) {
            return;
        }
        let event = shortening.unanswered.unwrap_or(cursor);
        let (config, limits) = (self.config.clone(), self.limits);
        let (time, stop) = (self.time.clone(), self.shutdown.clone());
        let question = async move {
            super::history::Pages::new(&config, limits, &time, &stop, false)?
                .stored(event)
                .await
        };
        shortening.state = State::Asking(event, Box::pin(question));
    }

    /// Drops what `answer` says is stored. Whatever fails here costs nothing: the log still holds every event, and the
    /// link asks again later.
    pub(super) async fn shorten(
        &mut self,
        shortening: &mut Shortening<'_>,
        answer: Option<(Seq, Answer)>,
    ) {
        let Some((event, answer)) = answer else {
            return;
        };
        let shortened = match answer {
            Ok(true) => self.journal.stored(event).await.map(|()| true),
            other => other,
        };
        let bytes = self.journal.log().borrow().bytes;
        match shortened {
            Ok(true) => {
                shortening.dropped = event;
                shortening.unanswered = None;
                shortening.again = SOON;
            }
            Ok(false) => {
                shortening.unanswered = Some(event);
                shortening.wait(bytes, shortening.again);
                shortening.again = LONGEST.min(shortening.again * 2);
            }
            Err(error) => {
                tracing::warn!(%error, "the journal wasn't shortened; it is tried again");
                shortening.wait(bytes, LONGEST);
            }
        }
    }
}
