//! Turns of the gateway's own that went with an environment that didn't start (GW-I-846 to GW-I-849): an agent team's wake, a
//! channel's, what a watcher printed and that a task's watchers ended. A failed start fails all that waits for it, and each of
//! these has a key that is used once, so none was ever sent again: no later message woke the reader, and nobody heard of the
//! watcher. Here the same row waits once more, under its key, never a second turn: by the clock, in growing steps, and at once
//! when a new message came or an environment of the task runs. No model is asked for it. A person's message never goes by itself
//! (they see it, and send it again), nor does a turn whose run failed.
//!
//! One that was given up is not among them ([`held::GIVEN_UP`]): only a newer message wakes its reader again.
//!
//! How often each was tried is kept in memory only: after a restart of the gateway the steps begin anew.
use super::{held, store};
use crate::{GatewayError, app::State, woken_again::Unread};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use tqa_types::ConversationId;
use uuid::Uuid;

/// Every half minute for five minutes, every five minutes for twenty, then every quarter of an hour: who watches or waits for an
/// answer is back within a minute after a short disturbance, and a long one costs four tries an hour.
fn pause(tries: u32) -> Duration {
    Duration::from_secs(match tries {
        0..10 => 30,
        10..14 => 300,
        _ => 900,
    })
}

/// At most this many tries in [`SPREAD`], over all tasks: an engine that is away fails them all in one moment, and would be
/// asked for all of them in one moment again.
const AT_ONCE: usize = 4;
const SPREAD: Duration = Duration::from_secs(10);
/// How often the gateway looks for a watcher's.
const EVERY: Duration = Duration::from_secs(5);
/// How often it asks the store though it knows of none: one whose commit nobody heard of (as GW-I-704).
const READ_AGAIN: Duration = Duration::from_mins(5);
/// Past this many counted turns the counts go: their steps begin anew.
const COUNTED: usize = 10_000;

/// The tries of some turns until now.
#[derive(Clone, Copy)]
struct Tried {
    tries: u32,
    /// When the last one was.
    at: OffsetDateTime,
    /// It was refused before any environment was asked for: nothing of it is stored.
    refused: bool,
}

/// What was tried again, by its task and key (a watcher's by its task).
static TRIES: LazyLock<Mutex<HashMap<(Uuid, String), Tried>>> = LazyLock::new(Mutex::default);
static RECENT: LazyLock<Mutex<Recent>> = LazyLock::new(Mutex::default);
/// A watcher's turn may wait for an environment.
static WATCHERS: AtomicBool = AtomicBool::new(true);

/// The tries of the last seconds.
#[derive(Default)]
struct Recent(VecDeque<Instant>);

impl Recent {
    /// Whether one more may go at `now`; it is counted then.
    fn take(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= SPREAD)
        {
            self.0.pop_front();
        }
        let goes = self.0.len() < AT_ONCE;
        if goes {
            self.0.push_back(now);
        }
        goes
    }
}

/// Which turns of a task.
#[derive(Clone, Copy)]
pub(crate) enum Turns<'a> {
    /// The team's or the channel's wake under this key.
    Wake(&'a str),
    /// All that its watchers said.
    Watchers,
}

impl Turns<'_> {
    fn counted(self, task: Uuid) -> (Uuid, String) {
        match self {
            Self::Wake(key) => (task, key.to_owned()),
            Self::Watchers => (task, String::new()),
        }
    }
}

/// Whether `key` is that of a turn a task's watchers sent.
fn watchers(key: &str) -> bool {
    key.starts_with("watcher-wake:") || key.starts_with(crate::watchers::ENDED_KEY)
}

/// `key`'s turn of some task was dropped with its environment: a watcher's is looked for from now on.
pub(crate) fn dropped(key: &str) {
    if watchers(key) {
        WATCHERS.store(true, Ordering::Release);
    }
}

/// Turns may have been dropped otherwise than by a start: a watcher's are looked for from now on.
pub(crate) fn look() {
    WATCHERS.store(true, Ordering::Release);
}

/// Whether the stored turn under `key` goes again by itself, as its page is told: the one rule, which the queries of [`read`],
/// [`go`] and [`pass`] ask of the store in the same words.
pub(crate) fn goes_again(
    key: &str,
    status: &str,
    (error, cause): (Option<&str>, Option<&str>),
) -> bool {
    watchers(key)
        && status == "failed"
        && held::start_failed(error)
        && cause != Some(held::GIVEN_UP)
}

/// What became of a turn that [`again`] was asked about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Again {
    /// None was dropped with a start: the caller goes on as before.
    None,
    /// It waits for its next try.
    Waits,
    /// It went: it is queued like any other.
    Goes,
}

/// The dropped turns, as the store has them: since when they fail, and when the last start did.
struct Dropped {
    since: OffsetDateTime,
    last: OffsetDateTime,
    error: Option<String>,
    given_up: bool,
    /// Since when an environment of the task is there that runs now, whoever asked for it.
    lives: Option<OffsetDateTime>,
}

/// How far the tries of some dropped turns are.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Step {
    tries: u32,
    /// When the last try ended: a start that failed, or a refusal.
    last: OffsetDateTime,
    refused: bool,
}

impl Dropped {
    /// The count belongs to the turns it was made for. Once those went, a turn dropped later is a new disturbance.
    fn step(&self, tried: Option<Tried>) -> Step {
        let Some(tried) = tried.filter(|tried| self.since <= tried.at) else {
            return Step {
                tries: 0,
                last: self.last,
                refused: false,
            };
        };
        let refused = tried.refused && tried.at > self.last;
        Step {
            tries: tried.tries,
            last: if refused { tried.at } else { self.last },
            refused,
        }
    }

    /// Given up, it waits for a newer message. A try refused since then was one for such a message, which still waits to be read,
    /// so from then on the clock counts as for any other (GW-I-868).
    const fn rests(&self, step: &Step) -> bool {
        self.given_up && !step.refused
    }

    /// An environment that runs ends the pause of a turn that had none. It changes nothing for one that its runtime is too old
    /// to read, nor for one refused since that environment came.
    fn cured(&self, step: &Step) -> bool {
        self.error.as_deref() != Some(held::RUNTIME_TOO_OLD)
            && self
                .lives
                .is_some_and(|since| !step.refused || since > step.last)
    }
}

async fn read(
    connection: &mut sqlx::PgConnection,
    task: Uuid,
    turns: Turns<'_>,
) -> Result<Option<Dropped>, GatewayError> {
    let key = match turns {
        Turns::Wake(key) => Some(key),
        Turns::Watchers => None,
    };
    let row = sqlx::query_as!(
        Dropped,
        "SELECT MIN(created_at) OVER () AS \"since!\", updated_at AS \"last!\", execution_error AS error, \
         execution_cause IS NOT DISTINCT FROM $4 AS \"given_up!\", \
         (SELECT s.created_at FROM sandbox_instances s WHERE s.conversation_id = $1 AND s.phase = 'live') AS lives \
         FROM idempotency WHERE conversation_id = $1 AND execution_status = 'failed' AND execution_error = ANY($3) \
         AND (key = $2 OR ($2 IS NULL AND execution_cause IS DISTINCT FROM $4 AND (starts_with(key, 'watcher-wake:') \
         OR starts_with(key, 'watchers-ended:')))) ORDER BY updated_at DESC LIMIT 1",
        task,
        key,
        &held::START_FAILED.map(str::to_owned),
        held::GIVEN_UP
    )
    .fetch_optional(connection)
    .await?;
    Ok(row)
}

/// How long until the next try of `dropped`; none once it is due.
fn left(dropped: &Dropped, step: &Step, now: OffsetDateTime) -> Option<Duration> {
    if dropped.cured(step) {
        return None;
    }
    let passed = Duration::try_from(now - step.last).unwrap_or_default();
    pause(step.tries)
        .checked_sub(passed)
        .filter(|left| !left.is_zero())
}

fn tried(of: &(Uuid, String)) -> Option<Tried> {
    let counts = TRIES.lock().unwrap_or_else(PoisonError::into_inner);
    counts.get(of).copied()
}

/// Counts a try of `of` after `before` others.
fn count(of: (Uuid, String), before: u32, refused: bool) {
    let mut counts = TRIES.lock().unwrap_or_else(PoisonError::into_inner);
    if counts.len() >= COUNTED {
        counts.clear();
    }
    let tried = Tried {
        tries: before.saturating_add(1),
        at: OffsetDateTime::now_utc(),
        refused,
    };
    counts.insert(of, tried);
}

/// Lets `turns` of the task wait for an environment again, when the last one didn't start and their next try is due: by the
/// clock, at once for a message that is newer than the last try (`unread`), and while an environment of the task runs. With
/// `team`, only while that team runs with the task in it, as its own turn is stored. A refused try counts as one that went.
///
/// # Errors
/// As the message route: the task may not run, its workspace isn't ready or is full; `409 team_ended`; storage failure.
pub(crate) async fn again(
    state: &State,
    id: &ConversationId,
    turns: Turns<'_>,
    (team, unread): (Option<Uuid>, Option<Unread>),
) -> Result<Again, GatewayError> {
    let task = crate::conversations::uuid(id)?;
    let of = turns.counted(task);
    let due = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        let Some(dropped) = read(&mut connection, task, turns).await? else {
            return Ok(None);
        };
        let step = dropped.step(tried(&of));
        let newer = match unread {
            Some(unread) => {
                crate::woken_again::newer(&mut connection, task, unread, step.last).await?
            }
            None => false,
        };
        let due =
            !dropped.rests(&step) && left(&dropped, &step, OffsetDateTime::now_utc()).is_none();
        Ok(Some((newer || due).then_some(step.tries)))
    })
    .await?;
    let before = match due {
        None => {
            TRIES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&of);
            return Ok(Again::None);
        }
        Some(None) => return Ok(Again::Waits),
        Some(Some(before)) => before,
    };
    if !RECENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take(Instant::now())
    {
        return Ok(Again::Waits);
    }
    match go(state, id, turns, team).await {
        Ok(true) => {
            count(of, before, false);
            Ok(Again::Goes)
        }
        Ok(false) => Ok(Again::None),
        // Only asked at a bad moment: nothing was found out about the task. Or its person may not run it, and it was given up:
        // counted, it would go by the clock once they may, and that is old by then.
        Err(
            error @ (GatewayError::Cancelled
            | GatewayError::Busy
            | GatewayError::Unauthorized
            | GatewayError::Denied(crate::workspaces::may_run::CODE)),
        ) => Err(error),
        Err(error) => {
            count(of, before, true);
            Err(error)
        }
    }
}

/// Gives up the dropped turns of `tasks`, whose person may not run them any more: a watcher's are withdrawn, and a wake goes
/// for a newer message only, so nothing old goes on when the person may run them again (GW-I-860). Who gives up more than one
/// turn holds their rows already, the oldest first (`manager::access::end_access`, GW-I-871).
///
/// # Errors
/// Storage failure.
pub(crate) async fn give_up(
    connection: &mut sqlx::PgConnection,
    tasks: &[Uuid],
) -> Result<(), GatewayError> {
    sqlx::query!(
        "UPDATE idempotency SET execution_status = CASE WHEN starts_with(key, 'watcher') THEN 'cancelled' ELSE 'failed' END, \
         execution_error = CASE WHEN starts_with(key, 'watcher') THEN NULL ELSE execution_error END, \
         execution_cause = $3, updated_at = CURRENT_TIMESTAMP WHERE conversation_id = ANY($1) \
         AND execution_status = 'failed' AND execution_error = ANY($2) AND (starts_with(key, 'watcher-wake:') \
         OR starts_with(key, 'watchers-ended:') OR starts_with(key, 'team-wake:') OR starts_with(key, 'channel-wake:'))",
        tasks,
        &held::START_FAILED.map(str::to_owned),
        held::GIVEN_UP
    )
    .execute(connection)
    .await?;
    Ok(())
}

/// Takes the rows of `task`'s failed turns, the oldest first.
async fn take(connection: &mut sqlx::PgConnection, task: Uuid) -> Result<(), GatewayError> {
    sqlx::query_scalar!(
        "SELECT key FROM idempotency WHERE conversation_id = $1 AND execution_status = 'failed' ORDER BY ordinal FOR UPDATE",
        task
    )
    .fetch_all(connection)
    .await?;
    Ok(())
}

/// Queues the dropped rows of `turns` again, in their order, as a new turn of the gateway's own is stored; false when there is
/// none any more.
async fn go(
    state: &State,
    id: &ConversationId,
    turns: Turns<'_>,
    team: Option<Uuid>,
) -> Result<bool, GatewayError> {
    let task = crate::conversations::uuid(id)?;
    let key = match turns {
        Turns::Wake(key) => Some(key),
        Turns::Watchers => None,
    };
    let went = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut transaction = state.pool.begin().await?;
        let active = sqlx::query_scalar!(
            "SELECT state FROM conversations WHERE id = $1 FOR UPDATE",
            task
        )
        .fetch_optional(&mut *transaction)
        .await?;
        if active.as_deref() != Some("active") {
            return Ok(false);
        }
        if let Err(refusal) = crate::workspaces::may_run::hold(&mut transaction, task).await {
            // The end of the right gives them up. This is for what an earlier release left behind (GW-I-861).
            if crate::workspaces::may_run::why_not(&mut transaction, task).await?.is_some() {
                take(&mut transaction, task).await?;
                give_up(&mut transaction, &[task]).await?;
                transaction.commit().await?;
            }
            return Err(refusal);
        }
        if let Some(team) = team {
            super::team_runs_with(&mut transaction, team, task).await?;
        }
        // Behind a run whose content was refused a watcher's reports wait with the others: no environment is asked for.
        let waits = key.is_none() && crate::watchers::waiting::refused(&mut transaction, task).await?;
        let status = if waits {
            crate::db::queue(
                &mut transaction,
                crate::db::Queue::Key(crate::watchers::waiting::PLACES),
            )
            .await?;
            "waiting"
        } else {
            "queued"
        };
        let admission = if waits {
            None
        } else {
            store::run_ready(state, &mut transaction, task, true, false).await?;
            Some(state.manager.admit(&mut transaction, task).await?)
        };
        let went = sqlx::query!(
            "UPDATE idempotency SET execution_status = $3, execution_error = NULL, execution_cause = NULL, held = false, \
             updated_at = CURRENT_TIMESTAMP WHERE conversation_id = $1 AND execution_status = 'failed' \
             AND execution_error = ANY($4) AND (key = $2 OR ($2 IS NULL AND execution_cause IS DISTINCT FROM $5 \
             AND (starts_with(key, 'watcher-wake:') OR starts_with(key, 'watchers-ended:'))))",
            task,
            key,
            status,
            &held::START_FAILED.map(str::to_owned),
            held::GIVEN_UP
        )
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if went == 0 {
            transaction.rollback().await?;
            return Ok(false);
        }
        transaction.commit().await?;
        if let Some((admission, _slot)) = admission {
            store::begin(state, id, &admission)?;
        }
        Ok(true)
    })
    .await?;
    if went && let Err(error) = held::publish(&state.pool, &state.events, id, None).await {
        tracing::warn!(conversation_id = %id, code = error.code(), "held messages notice not delivered");
    }
    Ok(went)
}

/// Looks for watchers' dropped turns now, then every [`EVERY`].
pub(crate) fn start(state: &Arc<State>) {
    let owned = state.clone();
    state.tasks.spawn(async move {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut quiet = crate::sweep_quiet::Quiet::new("the look for watchers' dropped turns");
        let mut read = None::<Instant>;
        loop {
            tokio::select! { biased;
                () = owned.cancel.cancelled() => break,
                _ = every.tick() => {}
            }
            let now = Instant::now();
            let again = read.is_none_or(|at| now.saturating_duration_since(at) >= READ_AGAIN);
            if !WATCHERS.swap(false, Ordering::AcqRel) && !again {
                continue;
            }
            read = Some(now);
            let outcome = pass(&owned).await;
            if !matches!(outcome, Ok(false)) {
                WATCHERS.store(true, Ordering::Release);
            }
            if !owned.cancel.is_cancelled() {
                quiet.note(&outcome.map(drop), tokio::time::Instant::now());
            }
        }
    });
}

/// One look: whether any is left. With wakes turned off, they end.
async fn pass(state: &State) -> Result<bool, GatewayError> {
    let off = state.config.tasks.watcher_wakes_per_hour == 0;
    let tasks = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        if off {
            sqlx::query!(
                "UPDATE idempotency SET execution_status = 'cancelled', updated_at = CURRENT_TIMESTAMP \
                 WHERE execution_status = 'failed' AND execution_error = ANY($1) AND (starts_with(key, 'watcher-wake:') \
                 OR starts_with(key, 'watchers-ended:'))",
                &held::START_FAILED.map(str::to_owned)
            )
            .execute(&state.pool)
            .await?;
            return Ok(Vec::<(OffsetDateTime, Uuid)>::new());
        }
        let rows = sqlx::query!(
            "SELECT i.conversation_id AS \"task!\", MAX(i.updated_at) AS \"last!\" FROM idempotency i \
             JOIN conversations c ON c.id = i.conversation_id \
             WHERE i.execution_status = 'failed' AND i.execution_error = ANY($1) AND c.state = 'active' \
             AND i.execution_cause IS DISTINCT FROM $2 \
             AND (starts_with(i.key, 'watcher-wake:') OR starts_with(i.key, 'watchers-ended:')) \
             GROUP BY i.conversation_id",
            &held::START_FAILED.map(str::to_owned),
            held::GIVEN_UP
        )
        .fetch_all(&state.pool)
        .await?;
        Ok(rows.into_iter().map(|row| (row.last, row.task)).collect())
    })
    .await?;
    let any = !tasks.is_empty();
    for task in &longest_first(tasks) {
        let id: ConversationId = task
            .to_string()
            .parse()
            .map_err(|_| GatewayError::StoreUnavailable)?;
        match again(state, &id, Turns::Watchers, (None, None)).await {
            Ok(_) => {}
            Err(GatewayError::Cancelled) => return Err(GatewayError::Cancelled),
            // That task's own: the others go on, and it is asked again at the next look.
            Err(error) => {
                tracing::debug!(conversation_id = %id, code = error.code(), "a watcher's turn waits on");
            }
        }
    }
    Ok(any)
}

/// Those that wait longest first, so that the few tries at a time reach everyone: since their last try, also one that was
/// refused and left no trace in the store.
fn longest_first(mut tasks: Vec<(OffsetDateTime, Uuid)>) -> Vec<Uuid> {
    for (last, task) in &mut tasks {
        if let Some(tried) = tried(&Turns::Watchers.counted(*task)) {
            *last = tried.at.max(*last);
        }
    }
    tasks.sort_unstable();
    tasks.into_iter().map(|(_, task)| task).collect()
}

/// What a task's page is told of its turns that wait for an environment.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Waiting {
    /// Since when they wait.
    #[serde(with = "time::serde::rfc3339")]
    since: OffsetDateTime,
    /// When the next start is tried, at the earliest.
    #[serde(with = "time::serde::rfc3339")]
    next_at: OffsetDateTime,
}

/// The task's turns that go again by themselves: its watchers', and the wakes under `keys`, which someone still waits for.
///
/// # Errors
/// Storage failure.
pub(crate) async fn waiting(
    connection: &mut sqlx::PgConnection,
    task: Uuid,
    keys: &[String],
) -> Result<Option<Waiting>, GatewayError> {
    let mut found: Option<Waiting> = None;
    for turns in std::iter::once(Turns::Watchers).chain(keys.iter().map(|key| Turns::Wake(key))) {
        let Some(dropped) = read(&mut *connection, task, turns).await? else {
            continue;
        };
        let step = dropped.step(tried(&turns.counted(task)));
        if dropped.rests(&step) {
            continue;
        }
        let next_at = step.last + pause(step.tries);
        found = Some(match found {
            None => Waiting {
                since: dropped.since,
                next_at,
            },
            Some(other) => Waiting {
                since: other.since.min(dropped.since),
                next_at: other.next_at.min(next_at),
            },
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{AT_ONCE, Dropped, Recent, SPREAD, Step, Tried, held, left, pause, watchers};
    use std::time::{Duration, Instant};
    use time::OffsetDateTime;

    // TEST: GW-U-390
    #[test]
    fn gw_u_390_the_tries_come_in_growing_steps() {
        let waits = |tries| pause(tries).as_secs();
        assert_eq!(
            (waits(0), waits(9)),
            (30, 30),
            "ten in the first five minutes"
        );
        assert_eq!(
            (waits(10), waits(13)),
            (300, 300),
            "four in the next twenty"
        );
        assert_eq!((waits(14), waits(u32::MAX)), (900, 900));
        let now = OffsetDateTime::UNIX_EPOCH + Duration::from_hours(1);
        let waits = |ago, tries| left(&dropped(now, ago), &step(now, ago, tries), now);
        assert_eq!(waits(10, 0), Some(Duration::from_secs(20)));
        assert_eq!(waits(30, 0), None, "due");
        assert_eq!(waits(30, 10), Some(Duration::from_secs(270)));
    }

    /// Dropped `ago` seconds before `now`, no environment running.
    fn dropped(now: OffsetDateTime, ago: u64) -> Dropped {
        Dropped {
            since: OffsetDateTime::UNIX_EPOCH,
            last: now - Duration::from_secs(ago),
            error: Some("sandbox_failed".into()),
            given_up: false,
            lives: None,
        }
    }

    fn step(now: OffsetDateTime, ago: u64, tries: u32) -> Step {
        Step {
            tries,
            last: now - Duration::from_secs(ago),
            refused: false,
        }
    }

    // TEST: GW-U-396
    #[test]
    fn gw_u_396_an_environment_ends_only_the_pause_that_it_cures() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::from_hours(1);
        let runs = |since: u64, error: &str| Dropped {
            lives: Some(now - Duration::from_secs(since)),
            error: Some(error.into()),
            ..dropped(now, 5)
        };
        let step = step(now, 5, 20);
        for error in held::START_FAILED {
            let waits = left(&runs(60, error), &step, now).is_some();
            assert_eq!(waits, error == held::RUNTIME_TOO_OLD, "{error}");
        }
        let refused = Step {
            refused: true,
            ..step
        };
        assert!(
            left(&runs(60, "sandbox_failed"), &refused, now).is_some(),
            "it was there when the try was refused"
        );
        assert_eq!(
            left(&runs(1, "sandbox_failed"), &refused, now),
            None,
            "it came after that"
        );
    }

    // TEST: GW-U-396
    #[test]
    fn gw_u_396_a_refused_try_counts_from_its_own_time() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::from_hours(1);
        let found = dropped(now, 300);
        let tried = |ago: u64, refused| Tried {
            tries: 3,
            at: now - Duration::from_secs(ago),
            refused,
        };
        let refused = found.step(Some(tried(4, true)));
        assert_eq!(
            (refused.tries, refused.last, refused.refused),
            (3, now - Duration::from_secs(4), true)
        );
        // One that went counts from the failure that the store has; so does one refused before that.
        assert_eq!(found.step(Some(tried(4, false))).last, found.last);
        assert_eq!(found.step(Some(tried(400, true))).last, found.last);
        let newer = Dropped {
            since: now - Duration::from_secs(2),
            ..dropped(now, 1)
        };
        assert_eq!(
            newer.step(Some(tried(4, true))).tries,
            0,
            "those that were tried went"
        );
    }

    // TEST: GW-U-390
    #[test]
    fn gw_u_390_an_engine_that_is_away_is_asked_a_few_times_at_once() {
        let (mut recent, now) = (Recent::default(), Instant::now());
        assert!((0..AT_ONCE).all(|_| recent.take(now)));
        assert!(!recent.take(now), "the next one waits");
        assert!(!recent.take(now + SPREAD.saturating_sub(Duration::from_millis(1))));
        assert!(recent.take(now + SPREAD));
    }

    // TEST: GW-U-397
    #[test]
    fn gw_u_397_only_what_goes_again_by_itself_says_so() {
        let goes = |key, status, error, cause| super::goes_again(key, status, (error, cause));
        let (report, failed) = ("watcher-wake:c:7", "failed");
        for error in held::START_FAILED {
            assert!(goes(report, failed, Some(error), None), "{error}");
            assert!(goes(report, failed, Some(error), Some("memory")), "{error}");
            assert!(
                goes("watchers-ended:c:s", failed, Some(error), None),
                "{error}"
            );
            assert!(
                !goes(report, failed, Some(error), Some(held::GIVEN_UP)),
                "{error}"
            );
            for other in ["team-wake:c:7", "channel-wake:c:m:7", "a person's"] {
                assert!(!goes(other, failed, Some(error), None), "{other}");
            }
            for status in ["queued", "waiting", "sending", "delivered", "cancelled"] {
                assert!(!goes(report, status, Some(error), None), "{status}");
            }
        }
        assert!(
            !goes(report, failed, Some("run_failed"), None) && !goes(report, failed, None, None)
        );
    }

    // TEST: GW-U-390
    #[test]
    fn gw_u_390_only_a_watchers_turns_are_looked_for() {
        assert!(watchers("watcher-wake:c:7") && watchers("watchers-ended:c:s"));
        for other in [
            "team-wake:c:7",
            "channel-wake:c:m:7",
            "task-undelivered:x",
            "team-start:c",
            "a person's",
        ] {
            assert!(!watchers(other), "{other}");
        }
    }

    // TEST: GW-U-396
    /// More refused tasks than four tries in ten seconds reach within a pause: the healthy one among them still gets its turn.
    #[test]
    fn gw_u_396_the_look_begins_with_the_one_tried_longest_ago() {
        let [refused, healthy, went] = [(); 3].map(|()| uuid::Uuid::now_v7());
        tried(refused, 3);
        let now = OffsetDateTime::now_utc();
        let ago = |seconds| now - Duration::from_secs(seconds);
        let order = super::longest_first(vec![
            (ago(900), refused),
            (ago(60), healthy),
            (ago(300), went),
        ]);
        assert_eq!(order, [went, healthy, refused]);
    }

    /// The task's watchers were tried `tries` times until now.
    fn tried(task: uuid::Uuid, tries: u32) {
        super::TRIES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                (task, String::new()),
                Tried {
                    tries,
                    at: OffsetDateTime::now_utc(),
                    refused: false,
                },
            );
    }

    // TEST: GW-I-865
    /// The reports of a long outage went. The next disturbance is a new one: it waited a quarter of an hour.
    #[sqlx::test]
    #[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
    async fn gw_i_865_a_new_disturbance_begins_with_the_first_step(
        pool: sqlx::PgPool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let task = crate::teams::first_turn::tests::member(&pool, "delivered").await?;
        let report = async |n: u8, ago: f64| {
            sqlx::query(
                "INSERT INTO idempotency (key, user_id, route, response_status, response_body, conversation_id, \
                 execution_status, execution_error, created_at, updated_at) SELECT 'watcher-wake:' || id || ':' || $2, owner_id, \
                 'r', 202, '{}', id, 'failed', 'sandbox_failed', now() - make_interval(secs => $3), now() \
                 FROM conversations WHERE id = $1",
            )
            .bind(task)
            .bind(i32::from(n))
            .bind(ago)
            .execute(&pool)
            .await
        };
        let step = async || -> Result<i64, Box<dyn std::error::Error>> {
            let mut connection = pool.acquire().await?;
            let found = super::waiting(&mut connection, task, &[])
                .await
                .map_err(|error| error.code())?
                .ok_or("none waits")?;
            let last: OffsetDateTime = sqlx::query_scalar(
                "SELECT MAX(updated_at) FROM idempotency WHERE conversation_id = $1 AND execution_status = 'failed'",
            )
            .bind(task)
            .fetch_one(&pool)
            .await?;
            Ok((found.next_at - last).whole_seconds())
        };
        report(1, 7200.0).await?;
        tried(task, 20);
        assert_eq!(step().await?, 900, "the outage goes on");
        sqlx::query("UPDATE idempotency SET execution_status = 'delivered', execution_error = NULL WHERE conversation_id = $1")
            .bind(task)
            .execute(&pool)
            .await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
        report(2, 0.0).await?;
        assert_eq!(step().await?, 30, "a new one");
        Ok(())
    }
}
