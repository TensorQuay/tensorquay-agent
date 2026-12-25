//! GW-I-520 to GW-I-522, GW-I-524 to GW-I-528, GW-I-543, GW-I-555 (ARCHITECTURE §4.4, reaper rule 1): a sandbox's
//! lifetime counts from its own start, also across restarts of the gateway. It counted from the new gateway's start,
//! so a sandbox outlived its limit by any number of restarts. Every restart keeps the fixture's frozen clock; a
//! sandbox's start is moved into the past in its record, as the database's clock isn't the test's. The lifetime is an
//! hour and the margins are minutes, so a slow computer's seconds change nothing.

#[path = "support/held_desktop.rs"]
mod held_desktop;
#[path = "support/fixture.rs"]
mod support;
use futures::SinkExt;
use held_desktop::{desktop, taken_over, until_holder};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, liveness};
use tokio_tungstenite::tungstenite::Message;
use tqa_sandbox::SandboxBackend;
use tqa_types::{ConversationId, Event, ServerFrame};
use uuid::Uuid;

/// A one-hour lifetime and a one-day idle window, so only the lifetime acts.
const CONFIG: &str = "[sandbox]\nmax_lifetime_seconds=3600\nidle_seconds=86400";
/// `[limits] io_timeout`, short: a message sent but never taken goes back to waiting after three of them.
const SHORT_IO: Duration = Duration::from_secs(2);
/// The gateway's grace for a busy sandbox at its lifetime (`manager::idle::LIFETIME_GRACE`).
const GRACE: Duration = Duration::from_mins(2);

/// [`CONFIG`] with [`SHORT_IO`].
fn short_io() -> String {
    format!("{CONFIG}\n[limits]\nio_timeout={}", SHORT_IO.as_secs())
}

const fn minutes(count: u64) -> Duration {
    Duration::from_mins(count)
}

/// The sandbox's record says that it started `ago` minutes before now (after now when negative).
async fn started_ago(f: &Fixture, id: &ConversationId, ago: i32) -> TestResult {
    let changed = sqlx::query(
        "UPDATE sandbox_instances SET started_at = CURRENT_TIMESTAMP - make_interval(mins => $2) \
         WHERE conversation_id = $1",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .bind(ago)
    .execute(&f.pool)
    .await?
    .rows_affected();
    assert_eq!(changed, 1, "the sandbox's record");
    Ok(())
}

/// Waits until the sandbox's worker has made one whole pass (it reads the clock in each).
async fn passes(f: &Fixture) -> TestResult {
    f.clock.observed().await?;
    f.clock.observed().await
}

async fn advance(f: &Fixture, by: Duration) -> TestResult {
    f.clock.advance(by);
    passes(f).await
}

fn destroyed(f: &Fixture) -> usize {
    f.backend.destroys.load(Ordering::SeqCst)
}

/// Waits for the retirement itself: a retired sandbox's worker stops reading the clock.
async fn retired(f: &Fixture, when: &str) -> TestResult {
    retired_within(f, liveness(), when).await
}

async fn retired_within(f: &Fixture, bound: Duration, when: &str) -> TestResult {
    tokio::time::timeout(bound, async {
        while destroyed(f) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| format!("the sandbox still runs {when}").into())
}

/// Dials the runtime of a sandbox the start found past its lifetime. The worker may retire that sandbox between the
/// link's registration and its `session.config` (seen on CI): the runtime is then told the gateway is restarting and to
/// dial again, so that refusal, and only that one, means there is no link. Any other first frame fails the test.
async fn old_runtime(
    f: &Fixture,
    task: &tqa_gateway::Conversation,
) -> Result<Option<support::runtime::Runtime>, Box<dyn std::error::Error>> {
    const REFUSED: &str = "configuration must precede every action, got ";
    match f.runtime(task).await {
        Ok(runtime) => Ok(Some(runtime)),
        Err(error) => {
            let frame = error
                .to_string()
                .strip_prefix(REFUSED)
                .and_then(|frame| serde_json::from_str::<serde_json::Value>(frame).ok());
            match frame {
                Some(frame)
                    if frame["type"] == "error"
                        && frame["code"] == "restarting"
                        && frame["retryable"] == true =>
                {
                    Ok(None)
                }
                _ => Err(error),
            }
        }
    }
}

// TEST: GW-I-525
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_525_several_short_gateway_lives_add_up_to_one_lifetime(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        passes(f).await?;
        for age in [25, 50] {
            advance(f, minutes(25)).await?;
            assert_eq!(destroyed(f), 0, "retired {age} minutes after its start");
            started_ago(f, &task.id, age).await?;
            drop(runtime);
            f.restart_keeping_clock().await?;
            runtime = f.runtime(&task).await?;
            passes(f).await?;
        }
        advance(f, minutes(5)).await?;
        assert_eq!(destroyed(f), 0, "retired 55 minutes after its start");
        f.clock.advance(minutes(5));
        retired(f, "an hour after its start, in the gateway's third life").await
    })
    .await
}

// TEST: GW-I-520
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_520_an_idle_sandbox_past_its_lifetime_goes_at_the_start(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        started_ago(f, &task.id, 120).await?;
        assert_eq!(destroyed(f), 0, "retired before the restart");
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = old_runtime(f, &task).await?;
        retired(f, "after a start that found it two hours old").await?;
        f.until_released(&task.id).await?;
        // The task goes on: its next message gets a new sandbox.
        let sent = f
            .action(
                &format!("/api/v1/conversations/{}/messages", task.id),
                &cookie,
                Some(&Uuid::now_v7().to_string()),
                &serde_json::json!({"text": "Go on.", "attachments": []}),
            )
            .await?;
        assert_eq!(sent.status(), 202, "{}", sent.text().await?);
        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-521
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_521_a_sandbox_within_its_lifetime_goes_at_its_own_time(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        started_ago(f, &task.id, 40).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = f.runtime(&task).await?;
        passes(f).await?;
        advance(f, minutes(15)).await?;
        assert_eq!(destroyed(f), 0, "retired 55 minutes after its start");
        f.clock.advance(minutes(5));
        retired(f, "an hour after its start, 20 minutes after the restart").await
    })
    .await
}

// TEST: GW-I-522
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_522_a_busy_sandbox_past_its_lifetime_gets_the_whole_grace_from_the_start(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&support::started(1, "long")?).await?;
        f.until_sequence(&task.id, 1).await?;
        passes(f).await?;
        started_ago(f, &task.id, 120).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = f.runtime(&task).await?;
        passes(f).await?;
        advance(f, GRACE.saturating_sub(Duration::from_secs(1))).await?;
        assert_eq!(destroyed(f), 0, "a busy sandbox gets the whole grace");
        f.clock.advance(Duration::from_secs(1));
        retired(f, "past the grace").await?;
        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        // The replacement is handed the run's journal to resume from.
        f.forget_runtime(&task.id)?;
        let replacement = f.runtime_of_sandbox(&task.id).await?;
        assert_eq!(replacement.config["last_stored_seq"], 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-526
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_526_a_replacement_s_lifetime_counts_from_the_replacement(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&support::started(1, "long")?).await?;
        f.until_sequence(&task.id, 1).await?;
        passes(f).await?;
        started_ago(f, &task.id, 40).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.forget_runtime(&task.id)?;
        f.clock.advance(Duration::from_secs(1));
        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        let replacement = f.runtime_of_sandbox(&task.id).await?;
        passes(f).await?;
        let minutes_old: f64 = sqlx::query_scalar(
            "SELECT (EXTRACT(EPOCH FROM CURRENT_TIMESTAMP - started_at) / 60)::float8 \
             FROM sandbox_instances WHERE conversation_id = $1",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert!(
            minutes_old < 10.0,
            "the replacement's record says it started {minutes_old:.0} minutes ago"
        );
        drop(replacement);
        Ok(())
    })
    .await
}

// TEST: GW-I-527
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_527_a_start_in_the_future_counts_as_now(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        // The database's clock was set back since the sandbox started.
        started_ago(f, &task.id, -30).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        let _runtime = f.runtime(&task).await?;
        passes(f).await?;
        advance(f, minutes(55)).await?;
        assert_eq!(destroyed(f), 0, "retired before a lifetime had passed");
        f.clock.advance(minutes(5));
        retired(f, "a lifetime after the restart").await
    })
    .await
}

/// The same limits, with a place for every sandbox of these cases.
const MANY: &str = "[admission]\nslots=8\nper_user=8\n[sandbox]\nmax_live=8\nmax_lifetime_seconds=3600\nidle_seconds=86400";
/// Long enough for every worker to have made several passes (one each 250 ms).
const QUIET: Duration = Duration::from_millis(1500);

/// `event` journaled now, by the runtime's clock.
fn now_at(seq: u64, event: Event) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        event,
    })
}

/// The task's sandbox as its record names it.
async fn sandbox(f: &Fixture, id: &ConversationId) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT sandbox_id FROM sandbox_instances WHERE conversation_id = $1",
    )
    .bind(Uuid::parse_str(id.as_str()).map_err(|error| sqlx::Error::Decode(error.into()))?)
    .fetch_optional(&f.pool)
    .await
    .map(Option::flatten)
}

/// Waits until `count` sandboxes have been retired since the test began, and none more.
async fn gone(f: &Fixture, count: usize, when: &str) -> TestResult {
    tokio::time::timeout(Duration::from_secs(15), async {
        while destroyed(f) < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| format!("{} of {count} sandboxes retired {when}", destroyed(f)))?;
    tokio::time::sleep(QUIET).await;
    assert_eq!(destroyed(f), count, "more sandboxes retired {when}");
    Ok(())
}

async fn post(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &serde_json::json!({"text": text, "attachments": []}),
        )
        .await?;
    assert_eq!(sent.status(), 202, "{}", sent.text().await?);
    Ok(())
}

// TEST: GW-I-520
/// A message that waited while the gateway was away isn't handed to a sandbox past its lifetime, whose run would keep it
/// going: it goes to the replacement.
/// The stopped gateway may already have begun to hand it over (GW-I-555), so `io_timeout` is short here too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_520_what_waited_at_the_start_goes_to_the_replacement(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, &short_io(), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        post(f, &cookie, &task.id, "Are you there?").await?;
        started_ago(f, &task.id, 120).await?;
        f.restart_keeping_clock().await?;
        // Refused, the old sandbox has no link to be given work on.
        if let Some(mut old) = old_runtime(f, &task).await? {
            let handed = support::runtime::expected_turn(&mut old).await;
            assert_eq!(handed, None, "the old sandbox was given new work");
        }
        retired(f, "after a start that found it two hours old").await?;
        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        f.forget_runtime(&task.id)?;
        let mut replacement = f.runtime_of_sandbox(&task.id).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut replacement)
                .await
                .as_deref(),
            Some("Are you there?")
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-555
/// A gateway that stops while it hands a message to a sandbox leaves the message as being sent. When the next start
/// finds that sandbox past its lifetime, the message must neither hold the sandbox forever nor be lost: it goes back
/// to waiting, the sandbox is retired, and the replacement gets it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_555_a_message_in_flight_at_a_restart_reaches_the_replacement(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, &short_io(), async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = f.runtime(&task).await?;
        passes(f).await?;
        drop(runtime);
        f.until_unlinked(&task.id).await?;
        post(f, &cookie, &task.id, "Are you there?").await?;
        // As the stopped gateway left it: it had begun to hand the message over.
        let sending = sqlx::query(
            "UPDATE idempotency SET execution_status = 'sending', updated_at = CURRENT_TIMESTAMP \
             WHERE conversation_id = $1 AND route LIKE '%/messages' AND execution_status = 'queued'",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?
        .rows_affected();
        assert_eq!(sending, 1, "the message's record");
        started_ago(f, &task.id, 120).await?;
        f.restart_keeping_clock().await?;
        if let Some(mut old) = old_runtime(f, &task).await? {
            let handed = support::runtime::expected_turn(&mut old).await;
            assert_eq!(handed, None, "the old sandbox was given the message");
        }
        retired_within(
            f,
            SHORT_IO * 3 + liveness(),
            "with a message being sent at the start that found it two hours old",
        )
        .await?;
        tokio::time::timeout(liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        f.forget_runtime(&task.id)?;
        let mut replacement = f.runtime_of_sandbox(&task.id).await?;
        assert_eq!(
            support::runtime::expected_turn(&mut replacement)
                .await
                .as_deref(),
            Some("Are you there?"),
            "the replacement gets the message"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-528
/// Seven sandboxes past their lifetime at one start: the three idle ones go at once; those at work go oldest first, the
/// next only when the one before has its replacement, and work on until then. The one whose watcher runs stays (GW-I-605).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_528_sandboxes_at_work_past_their_lifetime_go_one_at_a_time(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, MANY, async |f| {
        let (user, cookie) = f.admin().await?;
        f.clock.freeze();
        let (mut tasks, mut before) = (Vec::new(), Vec::new());
        // Tasks 0 to 2 are idle. The ages of the others don't follow the order they were made in: 6, 4, 5, then 3.
        for (n, minutes_old) in [200, 210, 220, 130, 150, 140, 160].into_iter().enumerate() {
            let task = f.conversation(user.id).await?;
            let mut runtime = f.runtime(&task).await?;
            if n == 5 {
                let watching = Event::WatcherStarted {
                    watcher: "w1".into(),
                    command: "tail -f chat.log".into(),
                };
                runtime.send(&now_at(1, watching)?).await?;
                runtime.send(&support::started(2, "woken")?).await?;
                f.until_sequence(&task.id, 2).await?;
            } else if n > 2 {
                runtime.send(&support::started(1, "long")?).await?;
                f.until_sequence(&task.id, 1).await?;
            }
            started_ago(f, &task.id, minutes_old).await?;
            before.push(sandbox(f, &task.id).await?);
            tasks.push(task);
        }
        f.restart_keeping_clock().await?;
        let mut links = Vec::new();
        for task in &tasks {
            links.push(f.runtime(task).await?);
        }
        gone(f, 3, "at the start: the idle ones").await?;
        for n in 3..7 {
            assert_eq!(
                sandbox(f, &tasks[n].id).await?,
                before[n],
                "task {n}'s, at work"
            );
        }
        // The one with a watcher stands in no line, though it is at work, and takes a message.
        let done = |run: &str| -> Result<Event, tqa_types::InvalidId> {
            Ok(Event::RunCompleted {
                run_id: run.parse()?,
            })
        };
        links[5].send(&now_at(3, done("woken")?)?).await?;
        f.until_sequence(&tasks[5].id, 3).await?;
        post(f, &cookie, &tasks[5].id, "Still there?").await?;
        assert_eq!(
            support::runtime::expected_turn(&mut links[5])
                .await
                .as_deref(),
            Some("Still there?")
        );
        links[5].send(&support::started(4, "short")?).await?;
        links[5].send(&now_at(5, done("short")?)?).await?;
        f.until_sequence(&tasks[5].id, 5).await?;

        // The oldest at work has the first turn, with its whole grace; nothing else goes until its replacement is up.
        f.clock.advance(GRACE);
        gone(f, 4, "two minutes after the start").await?;
        assert_ne!(sandbox(f, &tasks[6].id).await?, before[6], "the oldest");
        f.forget_runtime(&tasks[6].id)?;
        let _six = f.runtime_of_sandbox(&tasks[6].id).await?;
        tokio::time::sleep(QUIET).await;
        assert_eq!(destroyed(f), 4, "the second one gets its own grace");
        f.clock.advance(GRACE);
        gone(f, 5, "two minutes after the second turn began").await?;
        assert_ne!(sandbox(f, &tasks[4].id).await?, before[4], "the second");
        // Its replacement never registers: the next turn comes when this one has lasted 240 s, not before.
        f.clock
            .advance(GRACE.saturating_sub(Duration::from_secs(1)));
        tokio::time::sleep(QUIET).await;
        assert_eq!(destroyed(f), 5, "the second turn isn't over");
        f.clock.advance(Duration::from_secs(1));
        // The last turn begins, with its own grace.
        tokio::time::sleep(QUIET).await;
        assert_eq!(sandbox(f, &tasks[3].id).await?, before[3], "the youngest");
        f.clock.advance(GRACE);
        gone(f, 6, "after the last turn").await?;
        assert_ne!(sandbox(f, &tasks[3].id).await?, before[3], "the youngest");
        assert_eq!(sandbox(f, &tasks[5].id).await?, before[5], "a watcher's");
        Ok(())
    })
    .await
}

// TEST: GW-I-528
/// One that is lost while it waits has its replacement already: it gives up its turn, and the one after it goes next.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_528_one_lost_while_it_waits_gives_up_its_turn(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, MANY, async |f| {
        let (user, _) = f.admin().await?;
        f.clock.freeze();
        let (mut tasks, mut before) = (Vec::new(), Vec::new());
        for minutes_old in [160, 150, 140] {
            let task = f.conversation(user.id).await?;
            let mut runtime = f.runtime(&task).await?;
            runtime.send(&support::started(1, "long")?).await?;
            f.until_sequence(&task.id, 1).await?;
            started_ago(f, &task.id, minutes_old).await?;
            before.push(sandbox(f, &task.id).await?);
            tasks.push(task);
        }
        f.restart_keeping_clock().await?;
        let mut links = Vec::new();
        for task in &tasks {
            links.push(f.runtime(task).await?);
        }
        // Each worker is past its sandbox's start: one lost during it is a failed start, not a loss.
        tokio::time::sleep(QUIET).await;
        let creates = f.backend.creates.load(Ordering::SeqCst);
        let lost = f
            .backend
            .list()
            .await?
            .into_iter()
            .find(|handle| Some(&handle.id) == before[1].as_ref())
            .ok_or("the second sandbox")?;
        f.backend.lose(&lost).await?;
        links.remove(1);
        f.forget_runtime(&tasks[1].id)?;
        tokio::time::timeout(support::liveness(), async {
            while f.backend.creates.load(Ordering::SeqCst) == creates {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| "the lost sandbox got no replacement")?;
        let _second = f
            .runtime_of_sandbox(&tasks[1].id)
            .await
            .map_err(|error| format!("the replacement's runtime: {error}"))?;
        let renewed = sandbox(f, &tasks[1].id).await?;
        f.clock.advance(GRACE);
        // The removal of what was left of the lost one is the first.
        gone(f, 2, "two minutes after the start").await?;
        f.forget_runtime(&tasks[0].id)?;
        let _first = f.runtime_of_sandbox(&tasks[0].id).await?;
        tokio::time::sleep(QUIET).await;
        f.clock.advance(GRACE);
        gone(f, 3, "two minutes after the next turn began").await?;
        assert_ne!(sandbox(f, &tasks[2].id).await?, before[2], "the last one");
        assert_eq!(sandbox(f, &tasks[1].id).await?, renewed, "the lost one's");
        Ok(())
    })
    .await
}

// TEST: GW-I-524
/// A restart of the gateway ends a Take over, as its page's connection ends with it; it never ends the Desktop under the
/// person (no rule of the gateway's own does: the Product Owner, 18 Dec 2026). One held past its lifetime counts its
/// lifetime from that start, so the person takes it over again; one handed back before the stop goes at the start.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_524_a_desktop_held_past_its_lifetime_outlives_a_restart(pool: PgPool) -> TestResult {
    const TWO: &str = "[admission]\nslots=4\nper_user=4\n[desktop]\nmax_sessions=2\n[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
    Box::pin(support::run_restarting_with(pool, None, TWO, async |f| {
        let (user, cookie) = f.admin().await?;
        let (held, back) = (
            f.conversation(user.id).await?,
            f.conversation(user.id).await?,
        );
        f.clock.freeze();
        let mut links = Vec::new();
        for task in [&held, &back] {
            desktop(f, &task.id).await?;
            links.push(f.runtime(task).await?);
        }
        let (first, second) = (
            taken_over(f, &held.id, &cookie).await?,
            taken_over(f, &back.id, &cookie).await?,
        );
        let (mut page, _bridge) = second;
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        // Both notices are stored before the stop, which would end a write still going.
        tokio::time::timeout(liveness(), async {
            while sqlx::query_scalar::<_, i64>("SELECT count(*) FROM screen_notices")
                .fetch_one(&f.pool)
                .await?
                < 3
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok::<(), sqlx::Error>(())
        })
        .await??;
        sqlx::query(
            "UPDATE sandbox_instances SET started_at = CURRENT_TIMESTAMP - interval '2 hours'",
        )
        .execute(&f.pool)
        .await?;
        drop((first, page, links));
        let before = f.backend.destroys.load(Ordering::SeqCst);
        f.restart_keeping_clock().await?;
        let _links = (f.runtime(&held).await?, f.runtime(&back).await);
        tokio::time::timeout(liveness(), async {
            while f.backend.destroys.load(Ordering::SeqCst) == before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| "the one handed back didn't go at the start")?;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let left = f.backend.list_conversations().await?;
        assert!(
            left.contains(&held.id),
            "the Desktop held at the stop was removed"
        );
        assert!(!left.contains(&back.id), "the one handed back stayed");
        // The person takes it over again and holds it past the whole lifetime; handed back, it goes as any other.
        let (mut page, _bridge) = taken_over(f, &held.id, &cookie).await?;
        f.clock.advance(Duration::from_secs(61));
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(
            f.backend.list_conversations().await?.contains(&held.id),
            "held again"
        );
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        tokio::time::timeout(liveness(), async {
            while f
                .backend
                .list_conversations()
                .await
                .is_ok_and(|left| left.contains(&held.id))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| "handed back, it didn't go at its lifetime")?;
        Ok(())
    }))
    .await
}

/// Whether the fake backend still runs the task's sandbox.
async fn runs(f: &Fixture, id: &ConversationId) -> Result<bool, Box<dyn std::error::Error>> {
    Ok(f.backend.list_conversations().await?.contains(id))
}

// TEST: GW-I-543
/// A Desktop held at a stop counts its lifetime from that start for good: a second restart, with nobody having taken it
/// over again, doesn't end it, and it goes a whole lifetime after the first restart.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_543_a_desktop_held_at_a_stop_keeps_its_new_start_across_a_second_restart(
    pool: PgPool,
) -> TestResult {
    const DESKTOP: &str = "[admission]\nslots=4\nper_user=4\n[desktop]\nmax_sessions=2\n[sandbox]\nmax_lifetime_seconds=3600\nidle_seconds=86400";
    Box::pin(support::run_restarting_with(
        pool,
        None,
        DESKTOP,
        async |f| {
            let (user, cookie) = f.admin().await?;
            let task = f.conversation(user.id).await?;
            f.clock.freeze();
            desktop(f, &task.id).await?;
            let link = f.runtime(&task).await?;
            let held = taken_over(f, &task.id, &cookie).await?;
            tokio::time::timeout(liveness(), async {
                while sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM screen_notices WHERE kind = 'screen.taken_over'",
                )
                .fetch_one(&f.pool)
                .await?
                    == 0
                {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Ok::<(), sqlx::Error>(())
            })
            .await??;
            started_ago(f, &task.id, 120).await?;
            let before_first: time::OffsetDateTime = sqlx::query_scalar("SELECT CURRENT_TIMESTAMP")
                .fetch_one(&f.pool)
                .await?;
            drop((held, link));
            f.restart_keeping_clock().await?;
            let link = f.runtime(&task).await?;
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(
                runs(f, &task.id).await?,
                "the Desktop held at the stop was removed"
            );
            let started: time::OffsetDateTime = sqlx::query_scalar(
                "SELECT started_at FROM sandbox_instances WHERE conversation_id = $1",
            )
            .bind(Uuid::parse_str(task.id.as_str())?)
            .fetch_one(&f.pool)
            .await?;
            // Nobody takes it over; the gateway stops and starts again.
            drop(link);
            f.restart_keeping_clock().await?;
            let _link = f.runtime(&task).await?;
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(
                runs(f, &task.id).await?,
                "the second restart ended the Desktop"
            );
            f.clock.advance(minutes(55));
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(
                runs(f, &task.id).await?,
                "gone before a lifetime from the first restart"
            );
            f.clock.advance(minutes(6));
            tokio::time::timeout(support::liveness_times(2), async {
                while runs(f, &task.id).await.unwrap_or(true) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .map_err(|_| "it didn't go a lifetime after the first restart")?;
            assert!(
                started >= before_first,
                "its record still said it started two hours ago after the first restart"
            );
            Ok(())
        },
    ))
    .await
}
