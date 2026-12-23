//! The registered link's proof that its gateway is still there: one ping at a time, answered within `io_timeout`, sent
//! when a failed model call asks (CORE-U-062) or when nothing at all came for `link_silence` (RT-I-095). A gateway that
//! went without a close leaves a connection that looks open for good to a runtime with nothing to send.
use super::LinkProbe;
use futures::{Stream, StreamExt as _};
use std::{future::Future, pin::Pin, time::Duration};
use tqa_types::Sleeper;

/// The name of a probe's wait for its pong, so a test's fake clock can tell it from the `io_timeout` bounds of real
/// I/O, which last as long (RT-I-033).
pub const PROBE_WAIT: &str = "link.probe";
/// The name of the wait for anything at all from the gateway (RT-I-095).
pub const SILENCE_WAIT: &str = "link.silence";

type Wait<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// The wait that is over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Due {
    /// Nothing came for `link_silence`: a ping is to be sent, then [`Probing::sent`].
    Silent,
    /// No pong in time: the path is gone although no read failed yet.
    Unanswered,
}

/// What the link saw first.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Next<T> {
    /// Something was received, or the connection ended (`None`).
    Received(Option<T>),
    /// A wait was over with nothing to read.
    Due(Due),
}

pub(super) struct Probing<'a> {
    sleeper: &'a dyn Sleeper,
    /// How long the link may be silent before it is asked, and how long the pong may take.
    silence: Duration,
    pong: Duration,
    /// Runs from the last thing received. Finished once it was due: a ping is then in flight, and whatever is received
    /// next starts it anew.
    silent: Wait<'a>,
    /// The ping in flight, by the end of its wait.
    deadline: Option<Wait<'a>>,
    /// Those who asked and wait for the pong; none when the silence alone asked.
    asking: Vec<LinkProbe>,
}

impl<'a> Probing<'a> {
    pub fn new(sleeper: &'a dyn Sleeper, silence: Duration, pong: Duration) -> Self {
        Self {
            sleeper,
            silence,
            pong,
            silent: sleeper.sleep_named(silence, SILENCE_WAIT),
            deadline: None,
            asking: Vec::new(),
        }
    }

    /// `asker` waits for a pong: that of the ping in flight, else of one to be sent now (`true`).
    pub fn asked(&mut self, asker: LinkProbe) -> bool {
        self.asking.push(asker);
        self.deadline.is_none()
    }

    /// A ping went out.
    pub fn sent(&mut self) {
        self.deadline = Some(self.sleeper.sleep_named(self.pong, PROBE_WAIT));
    }

    /// Anything received: the gateway is there, and its silence counts from now.
    fn heard(&mut self) {
        self.silent = self.sleeper.sleep_named(self.silence, SILENCE_WAIT);
    }

    /// The pong came, or it never will: everyone who asked is told.
    pub fn answered(&mut self, reachable: bool) {
        self.deadline = None;
        for asker in self.asking.drain(..) {
            // The model call that asked may have gone meanwhile (its run was stopped).
            let _ = asker.send(reachable);
        }
    }

    /// What comes next from `read`, or the end of the wait that runs now. What is there to read goes first: a machine that
    /// was paused wakes with the time over and what came meanwhile unread, and a pong counts in the very moment its time
    /// ends. Dropped and called again without loss.
    pub async fn next<T>(&mut self, read: &mut (impl Stream<Item = T> + Unpin)) -> Next<T> {
        let received = tokio::select! {biased;
            received = read.next() => received,
            due = self.due() => return Next::Due(due),
        };
        self.heard();
        Next::Received(received)
    }

    /// The end of the wait that runs now. Dropped and called again without losing time: both waits are kept here.
    async fn due(&mut self) -> Due {
        if let Some(deadline) = &mut self.deadline {
            deadline.await;
            return Due::Unanswered;
        }
        (&mut self.silent).await;
        Due::Silent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;
    use tqa_testkit::{FakeClock, FakeSleeper};

    const SILENCE: Duration = Duration::from_mins(1);
    const PONG: Duration = Duration::from_secs(5);
    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// What is due now, if anything; asking changes nothing.
    async fn now(probing: &mut Probing<'_>) -> Option<Due> {
        tokio::select! {biased;
            due = probing.due() => Some(due),
            () = tokio::task::yield_now() => None,
        }
    }

    /// 2 s after a silence's ping a model call fails and asks: no second ping, and its wait ends with the first one's.
    async fn a_call_joins(reachable: bool) -> TestResult {
        let clock = FakeClock::new();
        let sleeper = FakeSleeper::new(clock.clone());
        let mut probing = Probing::new(&sleeper, SILENCE, PONG);
        assert_eq!(now(&mut probing).await, None);
        clock.advance(SILENCE)?;
        assert_eq!(now(&mut probing).await, Some(Due::Silent));
        probing.sent();
        assert_eq!(now(&mut probing).await, None);
        clock.advance(Duration::from_secs(2))?;
        let (asker, answer) = oneshot::channel();
        assert!(!probing.asked(asker), "one ping is enough");
        if reachable {
            probing.heard();
            probing.answered(true);
            assert_eq!(now(&mut probing).await, None, "the silence counts anew");
        } else {
            clock.advance(Duration::from_secs(3))?;
            assert_eq!(now(&mut probing).await, Some(Due::Unanswered));
            probing.answered(false);
        }
        assert_eq!(answer.await?, reachable);
        Ok(())
    }

    // TEST: RT-I-097
    #[tokio::test]
    async fn rt_i_097_a_model_call_joins_the_ping_of_a_silence_and_both_end_with_it() -> TestResult
    {
        a_call_joins(true).await?;
        a_call_joins(false).await
    }

    // TEST: RT-I-097
    #[tokio::test]
    async fn rt_i_097_a_silence_that_ends_during_a_model_calls_ping_asks_nothing_itself()
    -> TestResult {
        let clock = FakeClock::new();
        let sleeper = FakeSleeper::new(clock.clone());
        let mut probing = Probing::new(&sleeper, SILENCE, PONG);
        assert_eq!(now(&mut probing).await, None);
        clock.advance(SILENCE.saturating_sub(Duration::from_secs(2)))?;
        assert_eq!(now(&mut probing).await, None);
        let (asker, answer) = oneshot::channel();
        assert!(probing.asked(asker), "no ping goes yet");
        probing.sent();
        assert_eq!(now(&mut probing).await, None);
        // Past the 60 s with that ping still in flight; its pong then answers for both.
        clock.advance(Duration::from_secs(3))?;
        assert_eq!(now(&mut probing).await, None, "one ping is enough");
        probing.heard();
        probing.answered(true);
        assert!(answer.await?);
        assert_eq!(now(&mut probing).await, None);
        clock.advance(SILENCE.saturating_sub(Duration::from_secs(1)))?;
        assert_eq!(now(&mut probing).await, None);
        clock.advance(Duration::from_secs(1))?;
        assert_eq!(now(&mut probing).await, Some(Due::Silent));
        Ok(())
    }

    // TEST: RT-I-097
    #[tokio::test]
    async fn rt_i_097_a_frame_that_isnt_the_pong_doesnt_answer_for_it() -> TestResult {
        let clock = FakeClock::new();
        let sleeper = FakeSleeper::new(clock.clone());
        let mut probing = Probing::new(&sleeper, SILENCE, PONG);
        let (asker, mut answer) = oneshot::channel();
        assert!(probing.asked(asker), "no ping goes yet");
        probing.sent();
        assert_eq!(now(&mut probing).await, None);
        clock.advance(Duration::from_secs(4))?;
        probing.heard();
        assert_eq!(now(&mut probing).await, None);
        assert!(answer.try_recv().is_err(), "still open");
        clock.advance(Duration::from_secs(1))?;
        assert_eq!(now(&mut probing).await, Some(Due::Unanswered));
        Ok(())
    }

    // TEST: RT-I-097
    #[tokio::test]
    async fn rt_i_097_what_is_there_to_read_goes_before_a_wait_that_is_over() -> TestResult {
        // Many times over: an order left to chance would pass now and then.
        for _ in 0..16 {
            let clock = FakeClock::new();
            let sleeper = FakeSleeper::new(clock.clone());
            let mut probing = Probing::new(&sleeper, SILENCE, PONG);
            assert_eq!(now(&mut probing).await, None);
            // The gateway's ping lies unread as the silence ends: nothing is asked.
            clock.advance(SILENCE)?;
            let mut read = futures::stream::iter(["ping"]).chain(futures::stream::pending());
            assert_eq!(probing.next(&mut read).await, Next::Received(Some("ping")));
            assert_eq!(now(&mut probing).await, None, "the silence counts anew");
            // The pong comes in the very moment its time is over: the link stays.
            let (asker, answer) = oneshot::channel();
            assert!(probing.asked(asker), "no ping goes yet");
            probing.sent();
            assert_eq!(now(&mut probing).await, None);
            clock.advance(PONG)?;
            let mut read = futures::stream::iter(["pong"]).chain(futures::stream::pending());
            assert_eq!(probing.next(&mut read).await, Next::Received(Some("pong")));
            probing.answered(true);
            assert!(answer.await?);
            assert_eq!(now(&mut probing).await, None);
            // With nothing to read, a wait that is over is said.
            clock.advance(SILENCE)?;
            assert_eq!(probing.next(&mut read).await, Next::Due(Due::Silent));
            probing.sent();
            assert_eq!(now(&mut probing).await, None);
            clock.advance(PONG)?;
            assert_eq!(probing.next(&mut read).await, Next::Due(Due::Unanswered));
        }
        Ok(())
    }
}
