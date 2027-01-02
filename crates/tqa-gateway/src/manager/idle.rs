//! Activeness follows durable lifecycle events; idle time uses a monotonic clock.

use crate::GatewayError;
use tqa_types::{Event, RunId, Seq, ServerFrame};

/// How long a busy sandbox at its max lifetime may finish its run before it is retired busy: long
/// enough for a typical tool call and one model step, so little work is redone (fixed by design, not a setting).
pub(super) const LIFETIME_GRACE: std::time::Duration = std::time::Duration::from_mins(2);

/// How far a runtime's clock may be behind the gateway's database: a watcher journaled this long before its sandbox's
/// recorded start still counts as that sandbox's.
const CLOCK_SKEW: time::Duration = time::Duration::seconds(30);

/// A sandbox against its max lifetime.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Lifetime {
    /// Younger than its lifetime.
    Within,
    /// Past its lifetime with no active run: retire it.
    Retire,
    /// Past its lifetime and busy, within the grace: take no new work, let the run finish.
    Grace,
    /// Past its lifetime and the grace, still busy: retire it; the run resumes in a new sandbox.
    RetireBusy,
}

/// A running sandbox without a link, by the manager clock.
#[derive(Clone, Copy)]
struct Unlinked {
    since: std::time::Duration,
    /// When a pass last found it so.
    last: std::time::Duration,
    /// When a pass last asked whether work waits.
    asked: Option<std::time::Duration>,
}

pub(super) struct Idle {
    pub sequence: Seq,
    pub action: Option<time::OffsetDateTime>,
    active: Option<RunId>,
    since: std::time::Duration,
    started: std::time::Duration,
    /// How old the sandbox was when this worker took it over from an earlier gateway's. Kept beside `started`, as the
    /// clock begins with the gateway: an age taken off it would stop at its zero.
    before: std::time::Duration,
    /// The lifetime the sandbox was admitted with, once a pass has read it.
    cap: Option<std::time::Duration>,
    /// This worker's replacements of a sandbox that stopped unexpectedly.
    pub losses: super::losses::Losses,
    /// When a pass first saw the sandbox run without an address on its network, until one sees it back.
    off_network: Option<std::time::Duration>,
    /// How long the passes have found the running sandbox without a link.
    unlinked: Option<Unlinked>,
    /// The sandbox's watchers that started and haven't ended (ADR-0042), each with its start's place in the journal:
    /// while one runs, the sandbox isn't idle and isn't past its lifetime (GW-I-605).
    watching: std::collections::BTreeMap<String, Seq>,
    /// Whether a person holds the sandbox's screen (Take over): while they do, the sandbox isn't idle.
    held: bool,
    /// When this worker last renewed the workspace's lease for the person who holds the screen.
    renewed: Option<tokio::time::Instant>,
    /// Whether a renewal is owed now: a hold began or ended, and it isn't written yet.
    renewal_owed: bool,
    /// The sandbox's start by the wall clock: a watcher journaled before it was an earlier sandbox's.
    instance: Option<time::OffsetDateTime>,
    /// Where the sandbox's own watchers begin in the journal (`watchers_after`): one up to here was an earlier one's.
    after: Seq,
    /// The journal's end when the age of a sandbox found running was read: that age counts a watcher's end up to here.
    aged_at: Seq,
    clock: std::sync::Arc<dyn super::IdleClock>,
}

impl Idle {
    pub fn new(clock: std::sync::Arc<dyn super::IdleClock>) -> Self {
        Self {
            sequence: Seq::ZERO,
            action: None,
            active: None,
            since: clock.now(),
            started: clock.now(),
            before: std::time::Duration::ZERO,
            cap: None,
            losses: super::losses::Losses::default(),
            off_network: None,
            unlinked: None,
            watching: std::collections::BTreeMap::new(),
            held: false,
            renewed: None,
            renewal_owed: false,
            instance: None,
            after: Seq::ZERO,
            aged_at: Seq::ZERO,
            clock,
        }
    }

    /// The sandbox has no address on its network now: whether this pass is the first to see it so, and for how long it has
    /// been seen so.
    pub fn off_network(&mut self) -> (bool, std::time::Duration) {
        let now = self.now();
        let first = self.off_network.is_none();
        let since = *self.off_network.get_or_insert(now);
        (first, now.saturating_sub(since))
    }

    /// The sandbox has its address (again).
    pub fn on_network(&mut self) {
        self.off_network = None;
    }

    /// The running sandbox has no link now. Whether this pass asks if work waits for it: once passes at most `every` apart
    /// have found it so for `wait`, and no person holds the screen; the first such pass does, then one in `every`.
    pub fn asks_if_work_waits(
        &mut self,
        wait: std::time::Duration,
        every: std::time::Duration,
        held: bool,
    ) -> bool {
        let now = self.now();
        let (since, mut asked) = match self.unlinked {
            Some(Unlinked { since, last, asked }) if now.saturating_sub(last) <= every => {
                (since, asked)
            }
            _ => (now, None),
        };
        let asks = !held
            && now.saturating_sub(since) >= wait
            && asked.is_none_or(|asked| now.saturating_sub(asked) >= every);
        if asks {
            asked = Some(now);
        }
        self.unlinked = Some(Unlinked {
            since,
            last: now,
            asked,
        });
        asks
    }

    /// The sandbox's runtime is linked.
    pub fn linked(&mut self) {
        self.unlinked = None;
    }

    /// The manager clock's current reading.
    pub fn now(&self) -> std::time::Duration {
        self.clock.now()
    }

    /// The run in progress, when this worker has seen it start and not end.
    pub const fn active(&self) -> Option<&RunId> {
        self.active.as_ref()
    }

    pub fn action(&mut self, value: time::OffsetDateTime) {
        if self.action != Some(value) {
            self.action = Some(value);
            self.since = self.clock.now();
        }
    }

    pub fn observe(&mut self, frame: &ServerFrame) -> Result<(), GatewayError> {
        if let Some(sequence) = crate::wire::sequence(frame) {
            self.sequence = sequence;
        }
        let ServerFrame::Event { event, ts, seq, .. } = frame else {
            return Ok(());
        };
        match event {
            Event::RunStarted { run_id } | Event::RunResumed { run_id, .. } => {
                if self.active.as_ref().is_some_and(|active| active != run_id) {
                    return Err(GatewayError::StoreUnavailable);
                }
                self.active = Some(run_id.clone());
                self.since = self.clock.now();
            }
            Event::RunCompleted { run_id }
            | Event::RunCancelled { run_id, .. }
            | Event::RunFailed { run_id, .. } => {
                if self.active.as_ref() == Some(run_id) {
                    self.active = None;
                }
                self.since = self.clock.now();
            }
            Event::WatcherStarted { watcher, .. }
                if *seq > self.after && self.of_this_sandbox(ts) =>
            {
                self.watching.insert(watcher.clone(), *seq);
                self.since = self.clock.now();
            }
            Event::WatcherEnded { watcher, .. } if self.watching.remove(watcher).is_some() => {
                self.since = self.clock.now();
                if self.watching.is_empty() && *seq > self.aged_at {
                    self.lifetime_from_now();
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Whether a person holds the screen (Take over), as each pass finds it: while they do the sandbox isn't idle and
    /// isn't past its lifetime, and once they hand it back idle time counts from the hand-back, not from the run's end
    /// (GW-I-498).
    pub fn held(&mut self, held: bool) {
        if self.held != held {
            self.held = held;
            self.renewal_owed = true;
            self.since = self.clock.now();
        }
    }

    /// Whether the workspace's lease is to be renewed now: while a person holds the screen no run's heartbeats do it, so
    /// this worker does, a third of `ttl` apart as they are, and once more at the hand-back, for the run that follows
    /// until its first heartbeat (GW-I-499). One that failed stays due.
    pub fn renews_lease(&self, now: tokio::time::Instant, ttl: std::time::Duration) -> bool {
        self.renewal_owed
            || (self.held
                && self
                    .renewed
                    .is_none_or(|renewed| now.saturating_duration_since(renewed) >= ttl / 3))
    }

    pub const fn lease_renewed(&mut self, now: tokio::time::Instant) {
        self.renewed = Some(now);
        self.renewal_owed = false;
    }

    /// Whether an event stamped `ts` came from this sandbox's runtime: not before its start, give or take the clocks.
    fn of_this_sandbox(&self, ts: &str) -> bool {
        let Some(instance) = self.instance else {
            return true;
        };
        time::OffsetDateTime::parse(ts, &time::format_description::well_known::Rfc3339)
            .is_ok_and(|at| at >= instance - CLOCK_SKEW)
    }

    /// The sandbox's start by the wall clock, and where its own watchers begin in the journal: a sandbox started again has
    /// no watcher (ADR-0042), also when it keeps the record of the one it replaces (GW-I-537).
    pub fn instance(&mut self, created: time::OffsetDateTime, after: Seq) {
        if self.instance != Some(created) {
            self.instance = Some(created);
            self.watching.clear();
        }
        self.after = after;
        self.watching.retain(|_, started| *started > after);
    }

    /// The last watcher ended: the lifetime, which nothing counted while one ran, counts from here. Else a sandbox that
    /// had watched for days would be cut as its run stops a watcher to start another.
    fn lifetime_from_now(&mut self) {
        self.started = self.clock.now();
        self.before = std::time::Duration::ZERO;
    }

    /// The sandbox was replaced (a lost instance recreated): its lifetime starts again.
    pub fn started_now(&mut self) {
        self.started = self.clock.now();
        // The lost one's link says nothing about the new one's.
        self.linked();
        self.before = std::time::Duration::ZERO;
        self.cap = None;
        self.watching.clear();
    }

    /// The sandbox was found running at the gateway's start, `age` old when the journal ended at `aged_at`: since its start
    /// or its last watcher's end. One past its lifetime reaches it now: a busy one gets the whole grace, and it takes no
    /// new work from this worker's first pass on.
    pub fn adopted(
        &mut self,
        age: std::time::Duration,
        lifetime: std::time::Duration,
        aged_at: Seq,
    ) {
        self.aged_at = aged_at;
        self.started = self.clock.now();
        self.before = age.min(lifetime);
        self.cap = Some(lifetime);
    }

    /// The sandbox's age, across restarts of the gateway.
    fn age(&self) -> std::time::Duration {
        self.before
            .saturating_add(self.clock.now().saturating_sub(self.started))
    }

    /// Whether the last lifetime check found the sandbox past its cap (it then takes no new work); never while one of its
    /// watchers runs, whose wakes go to it.
    pub fn past_lifetime(&self) -> bool {
        self.watching.is_empty() && self.cap.is_some_and(|cap| self.age() >= cap)
    }

    /// Where the sandbox stands against its max lifetime (ARCHITECTURE §4.4, reaper rule 1), measured from its start.
    /// An idle sandbox is retired; a busy one gets [`LIFETIME_GRACE`] to finish and is then retired while busy, its run
    /// resuming from the journal in a new sandbox. While a person holds the screen it is within: only they end a Take
    /// over, and the next check after their hand-back retires it as before (GW-I-498). So it is while one of its watchers
    /// runs, which only a person, its agent or an administrator ends (ADR-0042, amended 25 Dec 2026).
    pub fn lifetime(&mut self, lifetime: std::time::Duration) -> Lifetime {
        self.cap = Some(lifetime);
        if self.held || !self.watching.is_empty() {
            return Lifetime::Within;
        }
        let age = self.age();
        if age < lifetime {
            return Lifetime::Within;
        }
        if self.active.is_none() {
            return Lifetime::Retire;
        }
        if age < lifetime.saturating_add(LIFETIME_GRACE) {
            Lifetime::Grace
        } else {
            Lifetime::RetireBusy
        }
    }

    pub fn expired(&self, window: std::time::Duration) -> bool {
        let elapsed = self.clock.now().saturating_sub(self.since);
        self.active.is_none() && self.watching.is_empty() && !self.held && elapsed >= window
    }
}

#[cfg(test)]
#[path = "idle_tests.rs"]
mod tests;
