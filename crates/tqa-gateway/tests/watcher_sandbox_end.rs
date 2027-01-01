//! GW-I-428: a sandbox that ends under running watchers wakes its task (ADR-0042 section 6, decided 14 Dec 2026 after
//! SBX-F-043 found them ending silently): when the sandbox is lost, and when the gateway starts again without it (at the
//! lifetime limit no more, since 25 Dec 2026: GW-I-605), the task gets one turn, marked as its first running watcher's, that names every watcher still
//! running with its command, says why the sandbox ended and how to start them again; a watcher that had ended is not
//! named, and no turn comes without one running, after the task is deleted, or with wakes off. GW-I-537: the sandbox that
//! follows has none of them. GW-I-641: the same when the runtime still wrote that its watchers ended with the sandbox.
#[path = "support/held_commit.rs"]
mod held_commit;
#[path = "support/fixture.rs"]
mod support;

use held_commit::{hold_commits, stall_commits_on_the_lock, until_a_commit_waits};
use reqwest::Method;
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult};
use tqa_sandbox::SandboxBackend;
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame, TurnOrigin, WatcherEndReason};
use uuid::Uuid;

/// A one-minute lifetime and a one-day idle window, so only the lifetime acts (as GW-I-066).
const LIFETIME_CONFIG: &str = "[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
const LIFETIME: Duration = Duration::from_mins(1);
/// Long enough for the gateway to have made a turn it was going to make.
const QUIET: Duration = Duration::from_secs(1);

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

fn started(
    seq: u64,
    watcher: &str,
    command: &str,
) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    now_at(
        seq,
        Event::WatcherStarted {
            watcher: watcher.into(),
            command: command.into(),
        },
    )
}

fn ended(
    seq: u64,
    watcher: &str,
    reason: WatcherEndReason,
) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    now_at(
        seq,
        Event::WatcherEnded {
            watcher: watcher.into(),
            reason,
            status: None,
        },
    )
}

/// The task's turns its sandbox's end made: text and origin, oldest first, delivered or waiting.
async fn end_turns(
    f: &Fixture,
    conversation: &ConversationId,
) -> Result<Vec<(String, Option<TurnOrigin>)>, Box<dyn std::error::Error>> {
    let rows: Vec<Option<Vec<u8>>> = sqlx::query_scalar(
        "SELECT queued_frame FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watchers-ended:%' \
         ORDER BY created_at",
    )
    .bind(Uuid::parse_str(conversation.as_str())?)
    .fetch_all(&f.pool)
    .await?;
    let mut turns = Vec::new();
    for frame in rows.into_iter().flatten() {
        if let ClientFrame::UserMessage { text, origin, .. } = ClientFrame::parse(&frame)? {
            turns.push((text, origin.map(|origin| *origin)));
        }
    }
    Ok(turns)
}

/// Waits for the task's first such turn.
async fn first_end_turn(
    f: &Fixture,
    conversation: &ConversationId,
) -> Result<(String, Option<TurnOrigin>), Box<dyn std::error::Error>> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        if let Some(turn) = end_turns(f, conversation).await?.into_iter().next() {
            return Ok(turn);
        }
        if tokio::time::Instant::now() > deadline {
            return Err("the task was never told its sandbox ended under its watchers".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn from(watcher: &str) -> TurnOrigin {
    TurnOrigin::Watcher {
        watcher: watcher.into(),
    }
}

/// The watchers the task's page lists (`GET .../watchers`): their ids.
async fn listed(
    f: &Fixture,
    conversation: &ConversationId,
    cookie: &str,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let (status, body) = support::call(
        f,
        Method::GET,
        &format!("/api/v1/conversations/{conversation}/watchers"),
        cookie,
        (None, None),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    Ok(body["watchers"]
        .as_array()
        .ok_or("watchers")?
        .iter()
        .filter_map(|watcher| watcher["id"].as_str().map(str::to_owned))
        .collect())
}

/// The next turn the runtime is sent: its text and origin.
async fn next_turn(
    runtime: &mut support::runtime::Runtime,
) -> Result<(String, Option<TurnOrigin>), Box<dyn std::error::Error>> {
    loop {
        if let ClientFrame::UserMessage { text, origin, .. } = runtime.action().await? {
            return Ok((text, origin.map(|origin| *origin)));
        }
    }
}

/// The task's sandbox stops unexpectedly under its watchers, and the gateway finds it gone.
async fn lose(f: &Fixture, runtime: support::runtime::Runtime) -> TestResult {
    f.clock.observed().await?;
    let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
    f.backend.lose(&lost).await?;
    drop(runtime);
    f.clock.observed().await
}

/// Moves the fake idle clock past the lifetime and waits for the sandbox's retirement.
async fn past_the_lifetime(f: &Fixture) -> TestResult {
    f.clock.observed().await?;
    f.clock.observed().await?;
    // A lifetime counts from the last watcher's end as a pass sees it, which may be after the first step of the clock.
    tokio::time::timeout(support::liveness(), async {
        while f.backend.destroys.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            f.clock.advance(LIFETIME + Duration::from_secs(1));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    Ok(())
}

// TEST: GW-I-428
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_a_lost_sandbox_wakes_the_task_naming_all_its_running_watchers(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime
            .send(&started(1, "w1", "tail -f orders.log")?)
            .await?;
        runtime
            .send(&ended(2, "w1", WatcherEndReason::StoppedByAgent)?)
            .await?;
        runtime.send(&started(3, "w2", "tail -f chat.log")?).await?;
        runtime
            .send(&started(4, "w3", "watch-stock --every 60")?)
            .await?;
        f.until_sequence(&task.id, 4).await?;
        lose(f, runtime).await?;
        let (text, origin) = first_end_turn(f, &task.id).await?;
        assert_eq!(origin, Some(from("w2")), "{text}");
        assert!(
            text.starts_with("Your watcher w2 ended: its sandbox stopped unexpectedly"),
            "{text}"
        );
        for named in [
            "w2",
            "tail -f chat.log",
            "w3",
            "watch-stock --every 60",
            "tqa-watch",
        ] {
            assert!(text.contains(named), "{named:?} in {text}");
        }
        assert!(
            !text.contains("orders.log"),
            "an ended watcher was named: {text}"
        );
        tokio::time::sleep(QUIET).await;
        assert_eq!(
            end_turns(f, &task.id).await?.len(),
            1,
            "one turn for the sandbox's end"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-428
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_without_a_running_watcher_the_lifetime_says_nothing(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        runtime
            .send(&ended(2, "w1", WatcherEndReason::StoppedByPerson)?)
            .await?;
        f.until_sequence(&task.id, 2).await?;
        past_the_lifetime(f).await?;
        tokio::time::sleep(QUIET).await;
        assert!(
            end_turns(f, &task.id).await?.is_empty(),
            "a turn without a running watcher"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-428
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_with_wakes_off_a_lost_sandbox_says_nothing(pool: PgPool) -> TestResult {
    let config = format!("{LIFETIME_CONFIG}\n[tasks]\nwatcher_wakes_per_hour=0");
    support::run_configured(pool, None, &config, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        f.until_sequence(&task.id, 1).await?;
        lose(f, runtime).await?;
        tokio::time::sleep(QUIET).await;
        assert!(
            end_turns(f, &task.id).await?.is_empty(),
            "a turn with wakes off"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-428
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_a_lost_sandbox_wakes_the_task_naming_its_running_watcher(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        f.until_sequence(&task.id, 1).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.clock.observed().await?;
        let (text, origin) = first_end_turn(f, &task.id).await?;
        assert_eq!(origin, Some(from("w1")), "{text}");
        assert!(
            text.starts_with("Your watcher w1 ended: its sandbox stopped unexpectedly"),
            "{text}"
        );
        assert!(text.contains("tail -f chat.log"), "{text}");
        // Told none is running, the page lists none either (review of #272: the replacement kept the row's start, so
        // the lost sandbox's watcher stayed listed, kept the replacement's slot and was told about at its next end).
        assert!(
            listed(f, &task.id, &cookie).await?.is_empty(),
            "the lost sandbox's watcher is still listed"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-428
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_a_sandbox_gone_at_the_gateway_s_start_wakes_the_task(pool: PgPool) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        f.until_sequence(&task.id, 1).await?;
        // The host restarted: the gateway comes back and its sandbox doesn't.
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.restart().await?;
        let (text, origin) = first_end_turn(f, &task.id).await?;
        assert_eq!(origin, Some(from("w1")), "{text}");
        assert!(
            text.starts_with("Your watcher w1 ended: its sandbox"),
            "{text}"
        );
        assert!(text.contains("tail -f chat.log"), "{text}");
        tokio::time::sleep(QUIET).await;
        assert_eq!(
            end_turns(f, &task.id).await?.len(),
            1,
            "one turn for the sandbox's end"
        );
        assert!(
            listed(f, &task.id, &cookie).await?.is_empty(),
            "the gone sandbox's watcher is still listed"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-428
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_a_deleted_task_is_told_nothing(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        f.until_sequence(&task.id, 1).await?;
        let (status, _) = support::call(
            f,
            Method::DELETE,
            &format!("/api/v1/conversations/{}", task.id),
            &cookie,
            (None, Some("delete-watched")),
        )
        .await?;
        assert!(status < 300, "{status}");
        // Its runtime, its token revoked, exits as a real one does and its container stops (as agent_teams_delete_live):
        // the worker finds the sandbox gone, and the task deleted.
        drop(runtime);
        for handle in f.backend.list().await? {
            if handle.conversation_id == task.id {
                f.backend.lose(&handle).await?;
            }
        }
        let begun = std::time::Instant::now();
        while f.backend.list_conversations().await?.contains(&task.id) {
            assert!(
                begun.elapsed() < support::liveness(),
                "the deleted task's sandbox stayed"
            );
            f.gateway.sandboxes().admission_pass_now().await?;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(QUIET).await;
        assert!(
            end_turns(f, &task.id).await?.is_empty(),
            "a deleted task was told"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-428
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_a_busy_sandbox_that_is_lost_wakes_the_task_too(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        runtime
            .send(&now_at(
                2,
                Event::RunStarted {
                    run_id: "long".parse()?,
                },
            )?)
            .await?;
        f.until_sequence(&task.id, 2).await?;
        // Its run resumes on a new one.
        lose(f, runtime).await?;
        let (text, origin) = first_end_turn(f, &task.id).await?;
        assert_eq!(origin, Some(from("w1")), "{text}");
        assert!(
            text.contains("stopped unexpectedly") && text.contains("tail -f chat.log"),
            "{text}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-695
/// Since 18.6.6 a run writes its own watchers' starts and stops: the page lists them during it, and a sandbox lost in
/// that very run tells the task once of the one still running.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_695_a_sandbox_lost_in_the_run_that_started_its_watcher_tells_the_task(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        let run_id: tqa_types::RunId = "long".parse()?;
        let in_run = |frame: ServerFrame| match frame {
            ServerFrame::Event { seq, ts, event, .. } => ServerFrame::Event {
                seq,
                run_id: Some(run_id.clone()),
                step: Some(1),
                ts,
                event,
            },
            other => other,
        };
        let run = Event::RunStarted {
            run_id: run_id.clone(),
        };
        runtime.send(&now_at(1, run)?).await?;
        let first = started(2, "w1", "tail -f old.log")?;
        runtime.send(&in_run(first)).await?;
        let second = started(3, "w2", "tail -f chat.log")?;
        runtime.send(&in_run(second)).await?;
        let stopped = ended(4, "w1", WatcherEndReason::StoppedByAgent)?;
        runtime.send(&in_run(stopped)).await?;
        f.until_sequence(&task.id, 4).await?;
        assert_eq!(listed(f, &task.id, &cookie).await?, ["w2"]);
        lose(f, runtime).await?;
        let (text, origin) = first_end_turn(f, &task.id).await?;
        assert_eq!(origin, Some(from("w2")), "{text}");
        assert!(
            text.contains("tail -f chat.log") && !text.contains("old.log"),
            "{text}"
        );
        assert_eq!(listed(f, &task.id, &cookie).await?, Vec::<String>::new());
        tokio::time::sleep(QUIET).await;
        assert_eq!(end_turns(f, &task.id).await?.len(), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-428
/// The turn waits behind the run resumed in the new sandbox, whose own first watcher is w1 too: stopping that one
/// withdraws no turn of the old sandbox's end (review of #272: GW-I-423's withdrawal matched the watcher's id alone).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_428_stopping_the_new_sandbox_s_w1_keeps_the_old_sandbox_s_turn(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        runtime
            .send(&now_at(
                2,
                Event::RunStarted {
                    run_id: "long".parse()?,
                },
            )?)
            .await?;
        f.until_sequence(&task.id, 2).await?;
        lose(f, runtime).await?;
        first_end_turn(f, &task.id).await?;
        f.forget_runtime(&task.id)?;
        let mut replacement = f.runtime(&task).await?;
        replacement
            .send(&started(3, "w1", "tail -f other.log")?)
            .await?;
        replacement
            .send(&ended(4, "w1", WatcherEndReason::StoppedByPerson)?)
            .await?;
        f.until_sequence(&task.id, 4).await?;
        replacement
            .send(&now_at(
                5,
                Event::RunCompleted {
                    run_id: "long".parse()?,
                },
            )?)
            .await?;
        let (text, origin) = next_turn(&mut replacement).await?;
        assert_eq!(origin, Some(from("w1")), "{text}");
        assert!(
            text.contains("stopped unexpectedly") && text.contains("tail -f chat.log"),
            "{text}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-523
/// A watcher's sandbox past its lifetime when the gateway starts stays (GW-I-605). One that is gone at the next start tells
/// its task once: not again at the start after that.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_523_a_watcher_s_sandbox_past_its_lifetime_at_a_start_stays_and_a_gone_one_tells_once(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        // The sandbox is two hours old, its watcher an hour.
        let hour_ago = time::OffsetDateTime::now_utc() - time::Duration::hours(1);
        let ServerFrame::Event { seq, event, .. } = started(1, "w1", "tail -f chat.log")? else {
            return Err("an event".into());
        };
        runtime
            .send(&ServerFrame::Event {
                seq,
                run_id: None,
                step: None,
                ts: hour_ago.format(&time::format_description::well_known::Rfc3339)?,
                event,
            })
            .await?;
        f.until_sequence(&task.id, 1).await?;
        drop(runtime);
        sqlx::query(
            "UPDATE sandbox_instances SET started_at = CURRENT_TIMESTAMP - interval '2 hours', \
             created_at = CURRENT_TIMESTAMP - interval '2 hours' WHERE conversation_id = $1",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?;
        f.restart_keeping_clock().await?;
        let runtime = f.runtime(&task).await?;
        tokio::time::sleep(QUIET).await;
        assert!(end_turns(f, &task.id).await?.is_empty(), "it was ended");
        let there = f.backend.list().await?.pop().ok_or("it was ended")?;
        f.backend.lose(&there).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        let (text, origin) = first_end_turn(f, &task.id).await?;
        assert_eq!(origin, Some(from("w1")));
        assert!(text.contains("tail -f chat.log"), "{text}");
        f.restart_keeping_clock().await?;
        tokio::time::sleep(QUIET).await;
        assert_eq!(end_turns(f, &task.id).await?.len(), 1, "told once");
        Ok(())
    })
    .await
}

/// A ten-minute lifetime and a one-minute idle window: a running watcher keeps its sandbox from both.
const IDLE_CONFIG: &str = "[sandbox]\nmax_lifetime_seconds=600\nidle_seconds=60";

/// The task's new sandbox takes the turn that tells of the old one's end and runs it; then what it says of the old
/// one's watcher: whether the page lists it, whether it keeps the new sandbox from going idle, and whether its end is
/// told again. Answers what was wrong.
async fn of_the_new_sandbox(
    f: &Fixture,
    task: &tqa_gateway::Conversation,
    cookie: &str,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let destroyed = || f.backend.destroys.load(std::sync::atomic::Ordering::SeqCst);
    let mut wrong = Vec::new();
    let mut runtime = f.runtime(task).await?;
    let (text, origin) = next_turn(&mut runtime).await?;
    assert_eq!(origin, Some(from("w1")), "{text}");
    let run: tqa_types::RunId = "told".parse()?;
    runtime
        .send(&now_at(
            2,
            Event::RunStarted {
                run_id: run.clone(),
            },
        )?)
        .await?;
    runtime
        .send(&now_at(3, Event::RunCompleted { run_id: run })?)
        .await?;
    f.until_sequence(&task.id, 3).await?;
    let listed = listed(f, &task.id, cookie).await?;
    if !listed.is_empty() {
        wrong.push(format!("the page lists {listed:?} in the new sandbox"));
    }
    f.clock.observed().await?;
    f.clock.observed().await?;
    let before = destroyed();
    f.clock.advance(Duration::from_secs(61));
    tokio::time::sleep(QUIET).await;
    if destroyed() == before {
        wrong.push("the new sandbox never goes idle".into());
        f.clock.advance(Duration::from_mins(10));
        tokio::time::sleep(QUIET).await;
    }
    let told = end_turns(f, &task.id).await?.len();
    if told != 1 {
        wrong.push(format!("the old sandbox's end was told {told} times"));
    }
    Ok(wrong)
}

// TEST: GW-I-537
/// A watcher started just before its sandbox's end isn't the next sandbox's, however soon that one starts.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_537_the_sandbox_after_a_lost_one_has_no_watcher_of_it(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, IDLE_CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        f.until_sequence(&task.id, 1).await?;
        lose(f, runtime).await?;
        first_end_turn(f, &task.id).await?;
        f.forget_runtime(&task.id)?;
        let wrong = of_the_new_sandbox(f, &task, &cookie).await?;
        assert!(wrong.is_empty(), "{wrong:#?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-537
/// The same for a sandbox that was gone when the gateway started: its record stays for the one that replaces it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_537_the_sandbox_after_one_gone_at_a_start_has_no_watcher_of_it(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, IDLE_CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        f.until_sequence(&task.id, 1).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.restart_keeping_clock().await?;
        first_end_turn(f, &task.id).await?;
        f.forget_runtime(&task.id)?;
        let wrong = of_the_new_sandbox(f, &task, &cookie).await?;
        assert!(wrong.is_empty(), "{wrong:#?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-541
/// A sandbox lost while its last event, a watcher's start, is being stored: that watcher ended with it like any other.
/// The task is told, and the replacement has no watcher of it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_541_a_watcher_being_journaled_as_its_sandbox_is_lost_ends_with_it(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, IDLE_CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        f.clock.observed().await?;
        stall_commits_on_the_lock(&f.pool).await?;
        let (release, held) = hold_commits(&f.pool).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        until_a_commit_waits(&f.pool).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        // Until the gateway has made the replacement, or for a while if it waits for the event with that.
        let _ = tokio::time::timeout(QUIET, async {
            while f.backend.list().await.is_ok_and(|there| there.is_empty()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        let _ = release.send(());
        held.await??;
        f.until_sequence(&task.id, 1).await?;
        let told = first_end_turn(f, &task.id).await;
        let listed = listed(f, &task.id, &cookie).await?;
        assert!(
            told.is_ok() && listed.is_empty(),
            "told: {told:?}; the page lists {listed:?}"
        );
        f.forget_runtime(&task.id)?;
        let wrong = of_the_new_sandbox(f, &task, &cookie).await?;
        assert!(wrong.is_empty(), "{wrong:#?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-541
/// The same when the event comes after the loss was noticed, while the replacement waits for its time.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_541_a_watcher_journaled_before_the_replacement_ends_with_the_lost_sandbox(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, IDLE_CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let destroyed = || f.backend.destroys.load(std::sync::atomic::Ordering::SeqCst);
        // The first loss is replaced at once, the second after a delay.
        for losses in 1..=2 {
            let runtime = f.runtime(&task).await?;
            f.clock.observed().await?;
            let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
            f.backend.lose(&lost).await?;
            drop(runtime);
            f.forget_runtime(&task.id)?;
            tokio::time::timeout(support::liveness(), async {
                while destroyed() < losses {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await?;
        }
        f.gateway
            .events()
            .append(&task.id, started(1, "w1", "tail -f chat.log")?)
            .await?;
        f.clock.observed().await?;
        assert!(f.backend.list().await?.is_empty(), "replaced at once");
        f.clock.advance(Duration::from_mins(1));
        let told = first_end_turn(f, &task.id).await;
        let listed = listed(f, &task.id, &cookie).await?;
        assert!(
            told.is_ok() && listed.is_empty(),
            "told: {told:?}; the page lists {listed:?}"
        );
        let wrong = of_the_new_sandbox(f, &task, &cookie).await?;
        assert!(wrong.is_empty(), "{wrong:#?}");
        Ok(())
    })
    .await
}

/// A sandbox whose runtime ended by its own error and still wrote its watchers' ends: w1 was stopped by the agent
/// before, w2 and w3 ran to the end.
async fn ends_by_its_own_error(
    f: &Fixture,
    task: &tqa_gateway::Conversation,
) -> Result<support::runtime::Runtime, Box<dyn std::error::Error>> {
    let mut runtime = f.runtime(task).await?;
    for frame in [
        started(1, "w1", "tail -f orders.log")?,
        ended(2, "w1", WatcherEndReason::StoppedByAgent)?,
        started(3, "w2", "tail -f chat.log")?,
        started(4, "w3", "watch-stock --every 60")?,
        ended(5, "w2", WatcherEndReason::SandboxEnded)?,
        ended(6, "w3", WatcherEndReason::SandboxEnded)?,
    ] {
        runtime.send(&frame).await?;
    }
    f.until_sequence(&task.id, 6).await?;
    Ok(runtime)
}

/// The task was told once, of w2 and w3 and not of w1.
async fn told_of_both(f: &Fixture, conversation: &ConversationId, why: &str) -> TestResult {
    let (text, origin) = first_end_turn(f, conversation).await?;
    assert_eq!(origin, Some(from("w2")), "{text}");
    assert!(
        text.starts_with("Your watcher w2 ended: its sandbox"),
        "{text}"
    );
    for named in [why, "tail -f chat.log", "w3", "watch-stock --every 60"] {
        assert!(text.contains(named), "{named:?} in {text}");
    }
    assert!(!text.contains("orders.log"), "a stopped one: {text}");
    tokio::time::sleep(QUIET).await;
    assert_eq!(end_turns(f, conversation).await?.len(), 1, "told once");
    Ok(())
}

// TEST: GW-I-641
/// "It ended with its sandbox" is why a watcher ended, not a sign that anybody knows: only the gateway can say it to
/// the agent. Before, it counted as an end like the agent's own stop, and the task watched nothing without knowing.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_641_watchers_ended_by_their_lost_sandbox_s_own_word_are_told(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, LIFETIME_CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = ends_by_its_own_error(f, &task).await?;
        assert!(
            listed(f, &task.id, &cookie).await?.is_empty(),
            "none of them runs any more, so the page lists none"
        );
        lose(f, runtime).await?;
        told_of_both(f, &task.id, "stopped unexpectedly").await
    })
    .await
}

// TEST: GW-I-641
/// The same when the sandbox is gone at the gateway's start: a host that shuts down lets the runtime write its word.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_641_watchers_ended_by_their_sandbox_s_word_before_a_restart_are_told(
    pool: PgPool,
) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let runtime = ends_by_its_own_error(f, &task).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.restart().await?;
        told_of_both(f, &task.id, "was gone when the gateway started again").await
    })
    .await
}

// TEST: GW-I-641
/// The runtime's word stored only after the task was told: it is not told a second time as the replacement starts.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_641_the_runtime_s_word_after_the_task_was_told_tells_nothing_again(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, IDLE_CONFIG, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let destroyed = || f.backend.destroys.load(std::sync::atomic::Ordering::SeqCst);
        // The first loss is replaced at once, the second after a delay.
        for losses in 1..=2 {
            let mut runtime = f.runtime(&task).await?;
            f.clock.observed().await?;
            if losses == 2 {
                runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
                f.until_sequence(&task.id, 1).await?;
            }
            let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
            f.backend.lose(&lost).await?;
            drop(runtime);
            f.forget_runtime(&task.id)?;
            tokio::time::timeout(support::liveness(), async {
                while destroyed() < losses {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await?;
        }
        first_end_turn(f, &task.id).await?;
        f.gateway
            .events()
            .append(&task.id, ended(2, "w1", WatcherEndReason::SandboxEnded)?)
            .await?;
        f.clock.observed().await?;
        assert!(f.backend.list().await?.is_empty(), "replaced at once");
        f.clock.advance(Duration::from_mins(1));
        tokio::time::timeout(support::liveness(), async {
            while f.backend.list().await.is_ok_and(|there| there.is_empty()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        tokio::time::sleep(QUIET).await;
        assert_eq!(end_turns(f, &task.id).await?.len(), 1, "told once");
        Ok(())
    })
    .await
}

// TEST: GW-I-835
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_835_a_crash_at_the_hour_s_limit_says_the_end_and_the_limit(
    pool: PgPool,
) -> TestResult {
    let config = format!("{LIFETIME_CONFIG}\n[tasks]\nwatcher_wakes_per_hour=1");
    support::run_configured(pool, None, &config, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&started(1, "w1", "tail -f chat.log")?).await?;
        let woke = Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec!["news".into()],
            left_out: 0,
            exit: None,
        };
        runtime.send_live(&now_at(2, woke)?).await?;
        let (_, origin) = next_turn(&mut runtime).await?;
        assert_eq!(origin, Some(from("w1")), "the hour's one wake");
        lose(f, runtime).await?;
        let (text, _) = first_end_turn(f, &task.id).await?;
        let limit = text.find("woke this task 1 times in the last hour");
        assert!(
            text.starts_with("Your watcher w1 ended: its sandbox stopped unexpectedly")
                && text.contains("tail -f chat.log"),
            "the end isn't said first: {text}"
        );
        assert!(limit.is_some(), "the limit isn't said: {text}");
        tokio::time::sleep(QUIET).await;
        assert_eq!(end_turns(f, &task.id).await?.len(), 1, "one turn for both");
        Ok(())
    })
    .await
}
