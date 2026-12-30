//! GW-I-461, at the moments in between: Kim takes the share back while a turn of Lee's is already handed to the runtime
//! but no run took it, while it is being sent, in the middle of a run's step, in the same instant as Lee's message, and
//! just before the gateway itself stops. None of those turns may go out later, not even when the share comes back, and a
//! run that the gateway ended leaves a history that goes on.
//!
//! `tqa-core/tests/ended_outside.rs` (CORE-U-099) has the runtime's side of such a history.
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;

use same_instant::{
    hold_start, hold_stored_turns, hold_task, until_done_or_waiting, until_waiting,
};
use shared_files::{
    CODE, Change, Result, World, creates, end_run, gets_sandbox, has_sandbox, lifecycle, message,
    next_turn, none_went_on, passes, reason, sandbox_ends, say, start_run, still_runs, task, turns,
    waiting, world,
};
use sqlx::PgPool;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use support::{
    Fixture, TestResult, liveness,
    runtime::{Runtime, expected_turn},
};
use tqa_types::{ConversationId, ErrorCode, Event, FinishReason, ServerFrame};

/// A turn that no run took is looked for after three of these: 6 s instead of 30.
const SHORT_BOUNDS: &str = "[limits]\nio_timeout=2\n";
/// Past those 6 s, and the pass after them.
const RECLAIMED: Duration = Duration::from_secs(9);

/// A sandbox's lifetime of a minute, and past it with a busy one's two minutes of grace.
const LIFETIME: &str = "[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400\n";
const PAST_THE_GRACE: Duration = Duration::from_secs(60 + 120 + 1);

const HANDED: &str = "change the oak table to 1 EUR";

/// Where the task's turns have got to, oldest first.
async fn states(f: &Fixture, id: &ConversationId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT execution_status FROM idempotency WHERE conversation_id = $1::uuid \
         AND queued_frame IS NOT NULL ORDER BY ordinal",
    )
    .bind(id.as_str())
    .fetch_all(&f.pool)
    .await?)
}

/// Lee's first question is answered by a run; the second message is handed to the runtime, and no run takes it.
async fn handed_over(f: &Fixture, w: &World, runtime: &mut Runtime) -> TestResult {
    message(f, &w.lee, &w.lees, "what does the oak table cost?").await?;
    assert_eq!(
        expected_turn(runtime).await.as_deref(),
        Some("what does the oak table cost?")
    );
    start_run(f, (&w.lees, runtime), (1, "run-1")).await?;
    end_run(runtime, (2, "run-1")).await?;
    f.until_sequence(&w.lees, 2).await?;
    message(f, &w.lee, &w.lees, HANDED).await?;
    assert_eq!(expected_turn(runtime).await.as_deref(), Some(HANDED));
    let started = Instant::now();
    while states(f, &w.lees).await? != ["delivered", "delivered"] {
        assert!(started.elapsed() < liveness(), "the turn isn't recorded");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

/// A turn that reaches `runtime` within `wait`, if any.
async fn turn_within(runtime: &mut Runtime, wait: Duration) -> Option<String> {
    let started = Instant::now();
    while started.elapsed() < wait {
        if let Some(text) = next_turn(runtime).await {
            return Some(text);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    None
}

/// The question that was answered keeps its record: it isn't one that was withdrawn.
async fn answered_one_stays(f: &Fixture, id: &ConversationId) -> Result<Option<String>> {
    let first = states(f, id).await?.into_iter().next();
    Ok((first.as_deref() != Some("delivered"))
        .then(|| format!("the answered message is now {first:?}")))
}

// TEST: GW-I-461
/// The runtime has the turn and says that it is busy, which puts a turn back to wait. Kim removed Lee in between.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_the_runtime_gives_back_is_not_sent_again(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        handed_over(f, &w, &mut runtime).await?;

        w.take_back(f, Change::Removed).await?;
        let made = creates(f);
        let busy = ServerFrame::Error {
            seq: None,
            code: ErrorCode::Busy,
            message: "a run is already active".into(),
            retryable: true,
            target: None,
            cause: None,
        };
        // Its link may be gone with its sandbox.
        let _ended_already = runtime.send(&busy).await;
        w.share_again(f).await?;
        let mut wrong = Vec::new();
        if let Some(text) = turn_within(&mut runtime, Duration::from_secs(3)).await {
            wrong.push(format!("it went out again: {text}"));
        }
        // Its old link may be gone, so a new sandbox could get the turn: none is made, and nothing waits for one.
        passes(f).await?;
        if creates(f) > made {
            wrong.push("a sandbox was made for it".into());
        }
        let left = waiting(f, &w.lees).await?;
        if left > 0 {
            wrong.push(format!("{left} turns of Lee's task wait"));
        }
        wrong.extend(answered_one_stays(f, &w.lees).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// The same turn, its runtime gone without a word: a turn that no run took is found again by its age. Lee has the share
/// back, and a sandbox without writing anything, as the files page starts one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_no_run_took_is_not_found_again_once_shared_again(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        SHORT_BOUNDS,
        async |f| {
            let w = world(f).await?;
            let mut runtime = f.runtime_for(&w.lees).await?;
            handed_over(f, &w, &mut runtime).await?;

            let when = w.take_back(f, Change::Removed).await?;
            let mut wrong = Vec::new();
            let ended = sandbox_ends(f, &w.lees, when).await?;
            if !ended {
                wrong.push("Lee's sandbox stayed".into());
            }
            w.share_again(f).await?;
            if ended {
                f.until_released(&w.lees).await?;
                f.forget_runtime(&w.lees)?;
                runtime = f.runtime_for(&w.lees).await?;
            }
            if let Some(text) = turn_within(&mut runtime, RECLAIMED).await {
                wrong.push(format!("it went out again: {text}"));
            }
            wrong.extend(answered_one_stays(f, &w.lees).await?);
            none_went_on(&wrong);
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-461
/// The gateway is handing the turn to a runtime that has stopped reading, so it is neither waiting nor delivered when
/// Kim removes Lee. The link then breaks, which puts a turn that wasn't taken back to wait.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_being_sent_is_withdrawn_too(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        let sandbox = runtime.sandbox.clone();
        runtime.close().await?;
        let stalled = f
            .gateway
            .stalled_link_for_test(&w.lees, sandbox, tqa_types::PROTOCOL_REVISION)
            .await?;
        message(f, &w.lee, &w.lees, HANDED).await?;
        let started = Instant::now();
        while stalled.waiting() == 0 {
            assert!(started.elapsed() < liveness(), "it was never being sent");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(states(f, &w.lees).await?, ["sending"]);

        w.take_back(f, Change::Removed).await?;
        assert_eq!(
            states(f, &w.lees).await?,
            ["cancelled"],
            "as Remove answers"
        );
        drop(stalled);
        let mut wrong = Vec::new();
        // Whichever comes first: the failed hand-over is recorded, or the turn is withdrawn for good.
        let started = Instant::now();
        while states(f, &w.lees).await? == ["sending"] {
            if started.elapsed() > liveness() {
                wrong.push("the turn is still being sent".into());
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let left = waiting(f, &w.lees).await?;
        if left > 0 {
            wrong.push(format!("{left} turns of Lee's task wait again"));
        }
        w.share_again(f).await?;
        if has_sandbox(f, &w.lees).await?
            && let Ok(mut runtime) = f.runtime_for(&w.lees).await
            && let Some(text) = turn_within(&mut runtime, Duration::from_secs(3)).await
        {
            wrong.push(format!("it went out once shared again: {text}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// Where in its step Lee's run is when Kim removes Lee.
#[derive(Clone, Copy, Debug)]
enum Moment {
    /// The answer is being written.
    Answering,
    /// A tool runs.
    ToolStarted,
    /// The model asked for a tool, and it hasn't started.
    ToolAskedFor,
}

/// `run-1` up to `moment`, as its runtime reports it, and the last sequence it used.
async fn run_up_to(
    f: &Fixture,
    (id, runtime): (&ConversationId, &mut Runtime),
    moment: Moment,
) -> Result<u64> {
    let call_id: tqa_types::ToolCallId = "call-1".parse()?;
    let mut events = vec![
        Event::RunStarted {
            run_id: "run-1".parse()?,
        },
        Event::StepStarted {
            step: 1,
            attempt: 1,
        },
        Event::TextDelta {
            text: "I'll change the price".into(),
        },
    ];
    if !matches!(moment, Moment::Answering) {
        events.extend([
            Event::ToolCall {
                call_id: call_id.clone(),
                name: "read_file".into(),
                arguments: serde_json::json!({"path": "prices.txt"}),
            },
            Event::ModelCompleted {
                step: 1,
                attempt: 1,
                finish_reason: FinishReason::ToolCalls,
            },
        ]);
    }
    if matches!(moment, Moment::ToolStarted) {
        events.push(Event::ToolStart { call_id });
    }
    let mut seq = 0;
    for event in events {
        seq += 1;
        runtime
            .send(&ServerFrame::Event {
                seq: seq.into(),
                run_id: Some("run-1".parse()?),
                step: (seq > 1).then_some(1),
                ts: "2026-01-01T00:00:00Z".into(),
                event,
            })
            .await?;
    }
    f.until_sequence(id, seq).await?;
    Ok(seq)
}

/// What is wrong with the end that the gateway gave `run-1` after `last`, its runtime's last event. The next runtime
/// reads this history back: without a gap, and with the run's end once, as that run's.
async fn ended_in_order(f: &Fixture, id: &ConversationId, last: u64) -> Result<Vec<String>> {
    let frames = f.gateway.events().read(id, 0.into(), 100).await?;
    let mut wrong = Vec::new();
    let mut ends = 0;
    for (index, frame) in frames.iter().enumerate() {
        let ServerFrame::Event {
            seq, run_id, event, ..
        } = frame
        else {
            wrong.push(format!("not an event: {frame:?}"));
            continue;
        };
        if *seq != u64::try_from(index + 1)?.into() {
            wrong.push(format!("{seq} stands at place {}", index + 1));
        }
        if let Event::RunCancelled { run_id: ended, .. } = event {
            ends += 1;
            if ended.as_str() != "run-1" || run_id.as_ref().is_some_and(|header| header != ended) {
                wrong.push(format!("another run's end: {frame:?}"));
            }
        }
    }
    if ends != 1 || u64::try_from(frames.len())? <= last {
        wrong.push(format!("the history has {ends} ends of its run"));
    }
    if !matches!(
        frames.last(),
        Some(ServerFrame::Event {
            event: Event::RunCancelled { .. },
            ..
        })
    ) {
        wrong.push(format!("the run's end isn't the last: {:?}", frames.last()));
    }
    Ok(wrong)
}

/// Kim removes Lee in the middle of a step; then the share comes back and Lee writes.
async fn a_step_cut(pool: PgPool, moment: Moment) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        let last = run_up_to(f, (&w.lees, &mut runtime), moment).await?;

        let when = w.take_back(f, Change::Removed).await?;
        let ended = sandbox_ends(f, &w.lees, when).await?;
        let mut wrong = Vec::new();
        if !ended {
            wrong.push(format!("{moment:?}: Lee's sandbox stayed"));
        }
        passes(f).await?;
        wrong.extend(ended_in_order(f, &w.lees, last).await?);

        w.share_again(f).await?;
        message(f, &w.lee, &w.lees, "hello again").await?;
        assert!(gets_sandbox(f, &w.lees).await?, "no sandbox for Lee's task");
        if ended {
            runtime = f.runtime_of_sandbox(&w.lees).await?;
        }
        let next = expected_turn(&mut runtime).await;
        if next.as_deref() != Some("hello again") {
            wrong.push(format!("what Lee wrote reached the task as {next:?}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_run_cut_while_it_answers_ends_in_order(pool: PgPool) -> TestResult {
    a_step_cut(pool, Moment::Answering).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_run_cut_while_a_tool_runs_ends_in_order(pool: PgPool) -> TestResult {
    a_step_cut(pool, Moment::ToolStarted).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_run_cut_before_its_tool_starts_ends_in_order(pool: PgPool) -> TestResult {
    a_step_cut(pool, Moment::ToolAskedFor).await
}

// TEST: GW-I-461
/// Lee's message was let in while the share was there, and is stored after Kim's Remove is through.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_message_let_in_before_the_removal_is_refused_after_it(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let made = creates(f);
        let held = hold_task(&f.pool, &w.lees).await?;
        let removed_first = async {
            until_waiting(&f.pool, 1).await?;
            w.take_back(f, Change::Removed).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (answer, removed) = tokio::join!(say(f, &w.lee, &w.lees, (HANDED, &[])), removed_first);
        removed?;
        let (status, answer) = answer?;
        let code = answer["error"]["code"].as_str().unwrap_or_default();
        let mut wrong = Vec::new();
        if (status, code) != (403, CODE) {
            wrong.push(format!("the message answered {status} {code}"));
        }
        let stored = turns(f, &w.lees, "").await?;
        if stored > 0 {
            wrong.push(format!("{stored} turns stored"));
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        if creates(f) > made {
            wrong.push("a sandbox started".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// Lee's message is stored, and its commit is under way when Kim removes Lee: whoever looks doesn't see the turn yet.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_message_stored_as_the_share_goes_is_withdrawn(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        record_turn_states(&f.pool).await?;
        let held = hold_stored_turns(&f.pool).await?;
        let removed = AtomicBool::new(false);
        let removal = async {
            until_waiting(&f.pool, 1).await?;
            let outcome = w.take_back(f, Change::Removed).await;
            removed.store(true, Ordering::SeqCst);
            outcome
        };
        let release = async {
            until_waiting(&f.pool, 1).await?;
            // The removal has to wait for the message: its answer says that nothing of Lee's is left.
            until_done_or_waiting(&f.pool, &removed, 2).await?;
            let waited = !removed.load(Ordering::SeqCst);
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(waited)
        };
        let (answer, removal, release, given) = tokio::join!(
            say(f, &w.lee, &w.lees, (HANDED, &[])),
            removal,
            release,
            given_to_a_started_sandbox(f, &w.lees)
        );
        assert!(
            release?,
            "Remove answered while a message let in before it was still being stored"
        );
        removal?;
        let (status, answer) = answer?;
        // It came first, so it may be accepted; it may not stay.
        assert!(matches!(status, 202 | 403), "{status} {answer}");
        // Lee could still edit when its sandbox was asked for, so one may have started: it may not stay, nor be given
        // the turn.
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, Instant::now()).await? {
            wrong.push("the sandbox started for it stayed".to_owned());
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        if let Some(text) = given {
            wrong.push(format!("the sandbox started for it got the turn: {text}"));
        }
        let seen: Vec<String> = sqlx::query_scalar("SELECT state FROM turn_states ORDER BY at")
            .fetch_all(&f.pool)
            .await?;
        if seen.iter().any(|state| state == "delivered")
            || (status == 202 && seen.last().map(String::as_str) != Some("cancelled"))
        {
            wrong.push(format!("the turn went through {seen:?}"));
        }
        if !f
            .gateway
            .events()
            .read(&w.lees, 0.into(), 10)
            .await?
            .is_empty()
        {
            wrong.push("the task's history has a run".into());
        }
        let made = creates(f);
        w.share_again(f).await?;
        passes(f).await?;
        if creates(f) > made {
            wrong.push("a sandbox started for it once shared again".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// From now on every state a stored turn goes through is kept.
async fn record_turn_states(pool: &PgPool) -> TestResult {
    sqlx::raw_sql(
        "CREATE TABLE turn_states (at bigserial, state text); \
         CREATE FUNCTION record_turn_state() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN INSERT INTO turn_states (state) VALUES (NEW.execution_status); RETURN NULL; END $$; \
         CREATE TRIGGER record_turn_state AFTER INSERT OR UPDATE ON idempotency FOR EACH ROW \
         WHEN (NEW.queued_frame IS NOT NULL) EXECUTE FUNCTION record_turn_state()",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Dials in as the runtime of a sandbox that starts for the task within two seconds, if one does: the turn it is
/// given, if any. One whose token is gone already is given nothing.
async fn given_to_a_started_sandbox(f: &Fixture, id: &ConversationId) -> Option<String> {
    let dialled = async {
        while f.backend.created(id).is_none() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let mut runtime = f.runtime_of_sandbox(id).await.ok()?;
        next_turn(&mut runtime).await
    };
    tokio::time::timeout(Duration::from_secs(2), dialled)
        .await
        .ok()
        .flatten()
}

// TEST: GW-I-461
/// The worker has looked whether Lee may run the task and goes to take the waiting turn, which the test holds; the share
/// goes meanwhile. Only the question asked with the turn in hand can still stop it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_being_claimed_as_the_share_goes_is_not_sent(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        message(f, &w.lee, &w.lees, HANDED).await?;
        passes(f).await?;
        let mut held = f.pool.begin().await?;
        let rows = sqlx::query(
            "SELECT key FROM idempotency WHERE conversation_id = $1::uuid AND execution_status = 'queued' FOR UPDATE",
        )
        .bind(w.lees.as_str())
        .fetch_all(&mut *held)
        .await?;
        assert_eq!(rows.len(), 1, "the message waits behind the run");
        end_run(&mut runtime, (2, "run-1")).await?;
        until_waiting(&f.pool, 1).await?;
        w.taken_back_by_an_earlier_release(f).await?;
        held.rollback().await?;

        let mut wrong = Vec::new();
        if let Some(text) = next_turn(&mut runtime).await {
            wrong.push(format!("the turn went out: {text}"));
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// Lee's run outlived its sandbox's lifetime while Kim's own task waited for the files: Kim's older turn has them now,
/// and Lee's run is open with no sandbox and no worker.
async fn a_run_left_without_a_sandbox(f: &Fixture, w: &World) -> TestResult {
    f.clock.freeze();
    let mut runtime = f.runtime_for(&w.lees).await?;
    start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
    f.clock.observed().await?;
    f.clock.observed().await?;
    message(f, &w.kim, &w.kims, "add the new chairs").await?;
    f.clock.advance(PAST_THE_GRACE);
    assert!(gets_sandbox(f, &w.kims).await?, "Kim's task gets the files");
    assert!(!has_sandbox(f, &w.lees).await?, "Lee's run has no sandbox");
    Ok(())
}

/// Lee's open run got its end, and once shared again nothing goes on with it.
async fn ended_without_a_sandbox(f: &Fixture, w: &World) -> TestResult {
    let until = Instant::now() + liveness();
    while f
        .gateway
        .events()
        .read(&w.lees, 1.into(), 1)
        .await?
        .is_empty()
        && Instant::now() < until
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let made = creates(f);
    w.share_again(f).await?;
    passes(f).await?;
    let mut wrong = ended_in_order(f, &w.lees, 1).await?;
    if creates(f) > made {
        wrong.push("a sandbox started for the old run".into());
    }
    none_went_on(&wrong);
    Ok(())
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_run_waiting_for_a_place_ends_too(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, LIFETIME, async |f| {
        let w = world(f).await?;
        a_run_left_without_a_sandbox(f, &w).await?;
        w.take_back(f, Change::Removed).await?;
        ended_without_a_sandbox(f, &w).await
    }))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_run_waiting_for_a_place_ends_at_the_next_start(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting_with(
        pool,
        None,
        LIFETIME,
        async |f| {
            let w = world(f).await?;
            a_run_left_without_a_sandbox(f, &w).await?;
            w.taken_back_by_an_earlier_release(f).await?;
            f.restart().await?;
            ended_without_a_sandbox(f, &w).await
        },
    ))
    .await
}

// TEST: GW-I-461
/// Lee's message has its place, and the sandbox is about to start, as Kim's Remove is stored: the start asks once more,
/// and none is made.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_sandbox_about_to_start_as_the_share_goes_is_not_made(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let made = creates(f);
        let stored = hold_stored_turns(&f.pool).await?;
        let removal = async {
            let start = hold_start(&f.pool, stored).await?;
            w.take_back(f, Change::Removed).await?;
            start.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (sent, removed) = tokio::join!(say(f, &w.lee, &w.lees, (HANDED, &[])), removal);
        sent?;
        removed?;
        passes(f).await?;
        assert_eq!(creates(f), made, "a sandbox was made for Lee's task");
        none_went_on(&still_runs(f, &w.lees, None).await?);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// Lee has two tasks on the files. The first one's sandbox hangs as it is removed; the second has a run open and no
/// sandbox, and gets its end all the same.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_hanging_teardown_keeps_no_other_run_open(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        let second = task(f, &w.lee, &w.workspace).await?;
        f.gateway
            .events()
            .append(&second, support::started(1, "run-1")?)
            .await?;

        f.backend.hold_destroy.store(true, Ordering::SeqCst);
        w.take_back(f, Change::Removed).await?;
        let until = Instant::now() + liveness();
        // The second's end and the first's teardown start beside each other: either may come first.
        while (latest_run(f, &second).await? != "run.cancelled"
            || f.backend.destroys.load(Ordering::SeqCst) == 0)
            && Instant::now() < until
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let (ended, torn_down) = (
            latest_run(f, &second).await?,
            f.backend.destroys.load(Ordering::SeqCst),
        );
        f.backend.hold_destroy.store(false, Ordering::SeqCst);
        f.backend.release_destroy.notify_waiters();
        assert!(torn_down > 0, "the first task's teardown was under way");
        assert_eq!(ended, "run.cancelled", "the second task's run");
        Ok(())
    }))
    .await
}

/// The task's last word about its run.
async fn latest_run(f: &Fixture, id: &ConversationId) -> Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT lifecycle FROM events WHERE conversation_id = $1::uuid AND lifecycle IS NOT NULL ORDER BY seq DESC LIMIT 1",
    )
    .bind(id.as_str())
    .fetch_one(&f.pool)
    .await?)
}

// TEST: GW-I-461
/// The gateway stops right after Kim's Remove is stored, before it ended Lee's sandbox: the share, the sandbox's token
/// and what waited are gone, the sandbox and its run are not. The next start finishes it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_stop_the_gateway_didn_t_get_to_is_made_at_its_start(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        let last = run_up_to(f, (&w.lees, &mut runtime), Moment::ToolStarted).await?;
        w.taken_back_by_an_earlier_release(f).await?;
        sqlx::query("DELETE FROM runtime_tokens WHERE conversation_id = $1::uuid")
            .bind(w.lees.as_str())
            .execute(&f.pool)
            .await?;
        f.restart().await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, Instant::now()).await? {
            wrong.push("the sandbox went on after the start".into());
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        wrong.extend(ended_in_order(f, &w.lees, last).await?);
        wrong.extend(reason(f, (&w.lee, &w.lees), Some(CODE)).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// The runtime has recorded Lee's message, not yet its run, when Kim removes Lee. The next runtime would start that
/// message by itself, so the gateway records the run that the runtime would have started, and its end.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_message_recorded_without_its_run_never_starts_later(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        handed_over(f, &w, &mut runtime).await?;
        let recorded = Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: HANDED.into(),
            attachments: vec![],
        };
        runtime.send(&lifecycle(3, recorded)).await?;
        f.until_sequence(&w.lees, 3).await?;

        let when = w.take_back(f, Change::Removed).await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, when).await? {
            wrong.push("Lee's sandbox stayed".into());
        }
        passes(f).await?;
        w.share_again(f).await?;
        passes(f).await?;
        // What the next runtime reads: nothing is left for it to start.
        let frames = f.gateway.events().read(&w.lees, 0.into(), 100).await?;
        let after: Vec<String> = frames[3..].iter().map(placed).collect::<Result<_>>()?;
        if after != ["4 run.started r-3", "5 run.cancelled r-3"] {
            wrong.push(format!("after the recorded message: {after:?}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// Measured: the whole test took about 2 s, and this work alone 20 s when the pass waited for the held row. The bound
/// lies between, with room for a loaded machine.
const UNHINDERED: Duration = Duration::from_secs(10);

/// An earlier release left Lee's turn waiting behind Sam's run, and withdrawing it doesn't work. Someone else's work, on
/// files of their own, starts all the same.
async fn another_s_work_starts(f: &Fixture, w: &World) -> TestResult {
    let sams = f.conversation(w.sam.id).await?;
    let asked = Instant::now();
    message(f, &w.sam, &sams.id, "my own prices, please").await?;
    let mut wrong = Vec::new();
    if !gets_sandbox(f, &sams.id).await? {
        wrong.push("Sam's work on other files never started".to_owned());
    }
    if asked.elapsed() > UNHINDERED {
        wrong.push(format!("Sam's work waited {:?}", asked.elapsed()));
    }
    if f.backend.created(&w.lees).is_some() {
        wrong.push("Lee's old turn got a sandbox".into());
    }
    none_went_on(&wrong);
    Ok(())
}

/// Lee's turn waits behind a run of Sam's on the same files; then the share goes as an earlier release took it.
async fn a_turn_left_waiting(f: &Fixture, w: &World) -> TestResult {
    let mut sams = f.runtime_for(&w.sams).await?;
    start_run(f, (&w.sams, &mut sams), (1, "run-1")).await?;
    message(f, &w.lee, &w.lees, "change it to 1 EUR").await?;
    Ok(())
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_someone_holds_keeps_no_other_work_waiting(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        a_turn_left_waiting(f, &w).await?;
        let mut holder = f.pool.begin().await?;
        sqlx::query("SELECT key FROM idempotency WHERE conversation_id = $1::uuid FOR UPDATE")
            .bind(w.lees.as_str())
            .fetch_all(&mut *holder)
            .await?;
        w.taken_back_by_an_earlier_release(f).await?;
        another_s_work_starts(f, &w).await?;
        holder.rollback().await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_that_can_t_be_withdrawn_keeps_no_other_work_waiting(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        a_turn_left_waiting(f, &w).await?;
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "CREATE FUNCTION refuse_withdrawal() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN RAISE EXCEPTION 'not this one'; END $$; \
             CREATE TRIGGER refuse_withdrawal BEFORE UPDATE ON idempotency FOR EACH ROW \
             WHEN (OLD.conversation_id = '{}' AND NEW.execution_status = 'cancelled') \
             EXECUTE FUNCTION refuse_withdrawal()",
            w.lees
        )))
        .execute(&f.pool)
        .await?;
        w.taken_back_by_an_earlier_release(f).await?;
        another_s_work_starts(f, &w).await
    }))
    .await
}

/// An event as "its sequence, its type, its run".
fn placed(frame: &ServerFrame) -> Result<String> {
    let frame = serde_json::to_value(frame)?;
    let word = |value: &serde_json::Value| value.as_str().unwrap_or("none").to_owned();
    Ok(format!(
        "{} {} {}",
        frame["seq"],
        word(&frame["event"]["type"]),
        word(&frame["event"]["run_id"])
    ))
}
