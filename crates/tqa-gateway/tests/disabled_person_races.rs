//! GW-I-444, at the moments in between: a person is switched off while a turn of theirs is already handed to the runtime
//! but no run took it, while it is being sent, in the middle of a run's step, and in the same instant as their message or
//! as their agent team's next turn. None of those turns may go out later, not even once the person is on again; a channel
//! that went on without them wakes their agent with its next post, not by itself; and a gateway that starts while the
//! person is off ends what an earlier release left running.
//!
//! `tqa-core/tests/ended_outside.rs` (CORE-U-099) has the runtime's side of a run that the gateway ended.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/deletion_instant.rs"]
mod deletion_instant;
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::{Agent, channel, post, text};
use deletion_instant::a_deletion_in_the_same_instant;
use reqwest::Method;
use same_instant::{
    hold_sign_ins, hold_stored_turns, hold_task, until_another_waits, until_done_or_waiting,
    until_this_waits, until_waiting,
};
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use support::{
    Fixture, TestResult, liveness,
    runtime::{Runtime, expected_turn},
};
use tqa_types::{ClientFrame, ConversationId, ErrorCode, Event, FinishReason, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);
/// A turn that no run took is looked for after three of these: 6 s instead of 30.
const SHORT_BOUNDS: &str = "[limits]\nio_timeout=2\n";
/// Past those 6 s, and the pass after them.
const RECLAIMED: Duration = Duration::from_secs(9);
/// `PostgreSQL` looks for a deadlock once, a second after a statement began to wait.
const DEADLOCK_LOOKED_FOR: Duration = Duration::from_millis(1500);

const EMAIL: &str = "person@example.com";
const HANDED: &str = "send the report to everyone";

/// The administrator's cookie, the person, and the person's task.
struct World {
    admin: String,
    person: Uuid,
    cookie: String,
    task: ConversationId,
}

async fn world(f: &Fixture) -> Result<World> {
    let (_, admin) = f.admin().await?;
    let (person, cookie) = f.member(EMAIL).await?;
    let task = f.conversation(person.id).await?.id;
    Ok(World {
        admin,
        person: person.id,
        cookie,
        task,
    })
}

impl World {
    /// The administrator switches the person off, or on again: the answer.
    async fn ask_to_switch(&self, f: &Fixture, disabled: bool) -> Result<(u16, Value)> {
        let path = format!("/api/v1/users/{}", self.person);
        let body = Some(json!({"disabled": disabled}));
        support::call(f, Method::PATCH, &path, &self.admin, (body, None)).await
    }
    async fn off(&self, f: &Fixture) -> TestResult {
        let (status, answer) = self.ask_to_switch(f, true).await?;
        assert_eq!((status, &answer["disabled"]), (200, &json!(true)));
        Ok(())
    }
    /// On again; the person signs in, and has written nothing.
    async fn on_again(&mut self, f: &Fixture) -> TestResult {
        let (status, answer) = self.ask_to_switch(f, false).await?;
        assert_eq!((status, &answer["disabled"]), (200, &json!(false)));
        let (_, cookie) = f.login(EMAIL).await?;
        self.cookie = cookie;
        Ok(())
    }
    /// The person's message to their task: the status and the answer.
    async fn say(&self, f: &Fixture, words: &str) -> Result<(u16, Value)> {
        let path = format!("/api/v1/conversations/{}/messages", self.task);
        let key = Uuid::now_v7().to_string();
        let body = Some(json!({"text": words}));
        support::call(f, Method::POST, &path, &self.cookie, (body, Some(&key))).await
    }
    async fn message(&self, f: &Fixture, words: &str) -> TestResult {
        let (status, answer) = self.say(f, words).await?;
        assert_eq!(status, 202, "{answer}");
        Ok(())
    }
}

/// `run-1`'s event at `seq`, as its runtime reports it.
async fn report(runtime: &mut Runtime, seq: u64, event: Event) -> TestResult {
    let stepless = matches!(
        event,
        Event::RunStarted { .. } | Event::RunCompleted { .. } | Event::RunCancelled { .. }
    );
    runtime
        .send(&ServerFrame::Event {
            seq: seq.into(),
            run_id: Some("run-1".parse()?),
            step: (!stepless).then_some(1),
            ts: "2026-01-01T00:00:00Z".into(),
            event,
        })
        .await
}

/// `run-1` up to a tool that runs: six events.
async fn run_with_a_tool(f: &Fixture, id: &ConversationId, runtime: &mut Runtime) -> TestResult {
    let call_id: tqa_types::ToolCallId = "call-1".parse()?;
    let events = [
        Event::RunStarted {
            run_id: "run-1".parse()?,
        },
        Event::StepStarted {
            step: 1,
            attempt: 1,
        },
        Event::TextDelta {
            text: "I'll write the report".into(),
        },
        Event::ToolCall {
            call_id: call_id.clone(),
            name: "read_file".into(),
            arguments: json!({"path": "report.txt"}),
        },
        Event::ModelCompleted {
            step: 1,
            attempt: 1,
            finish_reason: FinishReason::ToolCalls,
        },
        Event::ToolStart { call_id },
    ];
    for (seq, event) in (1_u64..).zip(events) {
        report(runtime, seq, event).await?;
    }
    f.until_sequence(id, 6).await
}

/// What is wrong with the end the gateway gave that run: one `run.cancelled`, right after its runtime's last event.
async fn ended_in_order(f: &Fixture, id: &ConversationId) -> Result<Vec<String>> {
    let frames = f.gateway.events().read(id, 6.into(), 100).await?;
    let ended = matches!(
        frames.as_slice(),
        [ServerFrame::Event { seq, run_id, event: Event::RunCancelled { run_id: ended, .. }, .. }]
            if *seq == 7.into() && ended.as_str() == "run-1" && run_id.as_ref().is_none_or(|run| run == ended)
    );
    Ok((!ended)
        .then(|| format!("after the run's last event: {frames:?}"))
        .into_iter()
        .collect())
}

/// The next turn the runtime is given, if any comes soon; a cancel isn't one, nor is the end of its link.
async fn next_turn(runtime: &mut Runtime) -> Option<String> {
    loop {
        match runtime.try_action(QUIET).await {
            Ok(Some(ClientFrame::UserMessage { text, .. })) => return Some(text),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return None,
        }
    }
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

async fn has_sandbox(f: &Fixture, id: &ConversationId) -> Result<bool> {
    Ok(f.backend.list_conversations().await?.contains(id))
}

/// Whether the task's sandbox ends (bounded).
async fn sandbox_ends(f: &Fixture, id: &ConversationId) -> Result<bool> {
    let started = Instant::now();
    while has_sandbox(f, id).await? {
        if started.elapsed() >= liveness() {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(true)
}

/// Passes of the admission queue, so a turn that may start does.
async fn passes(f: &Fixture) -> TestResult {
    for _ in 0..10 {
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// The runtime of the task's sandbox, once the queue has started one.
async fn started_runtime(f: &Fixture, id: &ConversationId) -> Result<Runtime> {
    let started = Instant::now();
    while !has_sandbox(f, id).await? {
        assert!(started.elapsed() < liveness(), "no sandbox for the task");
        passes(f).await?;
    }
    f.runtime_of_sandbox(id).await
}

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

/// What still waits to go out, or started, in the task of a person who is off.
async fn still_goes(f: &Fixture, id: &ConversationId, made: usize) -> Result<Vec<String>> {
    passes(f).await?;
    let mut wrong = Vec::new();
    let left = states(f, id).await?;
    if left
        .iter()
        .any(|state| state == "queued" || state == "sending")
    {
        wrong.push(format!("a turn still waits: {left:?}"));
    }
    if creates(f) > made {
        wrong.push("a sandbox started".into());
    }
    Ok(wrong)
}

fn creates(f: &Fixture) -> usize {
    f.backend.creates.load(Ordering::SeqCst)
}

fn none_went_on(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "after the person was switched off: {wrong:#?}"
    );
}

/// The person's message is handed to the runtime, and no run takes it.
async fn handed_over(f: &Fixture, w: &World, runtime: &mut Runtime) -> TestResult {
    w.message(f, HANDED).await?;
    assert_eq!(expected_turn(runtime).await.as_deref(), Some(HANDED));
    let started = Instant::now();
    while states(f, &w.task).await? != ["delivered"] {
        assert!(started.elapsed() < liveness(), "the turn isn't recorded");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

// TEST: GW-I-444
/// The runtime has the turn and says that it is busy, which puts a turn back to wait.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_turn_the_runtime_gives_back_is_not_sent_again(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        let mut runtime = f.runtime_for(&w.task).await?;
        handed_over(f, &w, &mut runtime).await?;
        w.off(f).await?;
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
        w.on_again(f).await?;
        let mut wrong = Vec::new();
        if let Some(text) = turn_within(&mut runtime, Duration::from_secs(3)).await {
            wrong.push(format!("it went out again: {text}"));
        }
        // Its old link may be gone, so a new sandbox could get the turn: none is made, and nothing waits for one.
        wrong.extend(still_goes(f, &w.task, made).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
/// The same turn, its runtime gone without a word: a turn that no run took is found again by its age. The person is on
/// again, and has a sandbox without writing anything, as the files page starts one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_turn_no_run_took_is_not_found_again_once_on_again(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        SHORT_BOUNDS,
        async |f| {
            let mut w = world(f).await?;
            let mut runtime = f.runtime_for(&w.task).await?;
            handed_over(f, &w, &mut runtime).await?;
            w.off(f).await?;
            let mut wrong = Vec::new();
            let ended = sandbox_ends(f, &w.task).await?;
            if !ended {
                wrong.push("the sandbox stayed".into());
            }
            w.on_again(f).await?;
            if ended {
                f.until_released(&w.task).await?;
                f.forget_runtime(&w.task)?;
                runtime = f.runtime_for(&w.task).await?;
            }
            if let Some(text) = turn_within(&mut runtime, RECLAIMED).await {
                wrong.push(format!("it went out again: {text}"));
            }
            none_went_on(&wrong);
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-444
/// The gateway is handing the turn to a runtime that has stopped reading; the link then breaks, which puts a turn that
/// wasn't taken back to wait.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_turn_being_sent_is_withdrawn_too(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.task).await?;
        let sandbox = runtime.sandbox.clone();
        runtime.close().await?;
        let stalled = f
            .gateway
            .stalled_link_for_test(&w.task, sandbox, tqa_types::PROTOCOL_REVISION)
            .await?;
        w.message(f, HANDED).await?;
        let started = Instant::now();
        while stalled.waiting() == 0 {
            assert!(started.elapsed() < liveness(), "it was never being sent");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(states(f, &w.task).await?, ["sending"]);

        w.off(f).await?;
        let made = creates(f);
        drop(stalled);
        // Whichever comes first: the failed hand-over is recorded, or the turn is withdrawn for good.
        let started = Instant::now();
        while states(f, &w.task).await? == ["sending"] && started.elapsed() < liveness() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        none_went_on(&still_goes(f, &w.task, made).await?);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
/// Their run ends with a tool call open. The history it leaves is read back by the next runtime, when they are on again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_run_cut_while_a_tool_runs_ends_in_order(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        let mut runtime = f.runtime_for(&w.task).await?;
        run_with_a_tool(f, &w.task, &mut runtime).await?;
        w.off(f).await?;
        let mut wrong = Vec::new();
        let ended = sandbox_ends(f, &w.task).await?;
        if !ended {
            wrong.push("the run's sandbox stayed".into());
        }
        passes(f).await?;
        wrong.extend(ended_in_order(f, &w.task).await?);

        w.on_again(f).await?;
        w.message(f, "hello again").await?;
        if ended {
            runtime = started_runtime(f, &w.task).await?;
        }
        let next = expected_turn(&mut runtime).await;
        if next.as_deref() != Some("hello again") {
            wrong.push(format!("what they wrote reached the task as {next:?}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
/// The message was let in while the person was on, and is stored after the switching off is through.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_message_let_in_before_they_are_off_is_refused_after_it(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let made = creates(f);
        let held = hold_task(&f.pool, &w.task).await?;
        let off_first = async {
            until_waiting(&f.pool, 1).await?;
            w.off(f).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (answer, off) = tokio::join!(w.say(f, HANDED), off_first);
        off?;
        let (status, answer) = answer?;
        let mut wrong = Vec::new();
        if !matches!(status, 401 | 403) {
            wrong.push(format!("the message answered {status} {answer}"));
        }
        let stored = states(f, &w.task).await?;
        if !stored.is_empty() {
            wrong.push(format!("it was stored: {stored:?}"));
        }
        wrong.extend(still_goes(f, &w.task, made).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
/// The message is stored, and its commit is under way when the person is switched off. A sandbox may start for it, but
/// it never runs and is gone within the bound.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_message_stored_as_they_are_switched_off_is_withdrawn(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        record_turn_states(&f.pool).await?;
        let held = hold_stored_turns(&f.pool).await?;
        let done = AtomicBool::new(false);
        let switching = async {
            until_waiting(&f.pool, 1).await?;
            let outcome = w.off(f).await;
            done.store(true, Ordering::SeqCst);
            outcome
        };
        let release = async {
            until_waiting(&f.pool, 1).await?;
            // The person is off, or that waits for the message too.
            until_done_or_waiting(&f.pool, &done, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (answer, off, release, given) = tokio::join!(
            w.say(f, HANDED),
            switching,
            release,
            given_to_a_started_sandbox(f, &w.task)
        );
        release?;
        off?;
        let (status, answer) = answer?;
        // It came first, so it may be accepted; it may not stay.
        assert!(matches!(status, 202 | 401 | 403), "{status} {answer}");
        // The person was still on when its sandbox was asked for, so one may have started: it may not stay, nor be given
        // the turn, and nothing of theirs may run. Not "no sandbox starts", as when a share is taken back: to refuse that
        // start, the start would hold the person's row, and the administrator's switching off would wait for it, measured
        // there at seconds.
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.task).await? {
            wrong.push("the sandbox started for it stayed".to_owned());
        }
        if let Some(text) = given {
            wrong.push(format!("the sandbox started for it got the turn: {text}"));
        }
        passes(f).await?;
        let left = states(f, &w.task).await?;
        if left
            .iter()
            .any(|state| state == "queued" || state == "sending")
        {
            wrong.push(format!("a turn still waits: {left:?}"));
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
            .read(&w.task, 0.into(), 10)
            .await?
            .is_empty()
        {
            wrong.push("the task's history has a run".into());
        }
        let made = creates(f);
        w.on_again(f).await?;
        passes(f).await?;
        if creates(f) > made {
            wrong.push("a sandbox started for it once they were on again".into());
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

// TEST: GW-I-444
/// An earlier release only marked the person off, and their run went on; the gateway is then updated while they are off.
/// The same state is left when the gateway stops between switching them off and ending their sandbox.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_run_left_going_ends_when_the_gateway_starts(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.task).await?;
        run_with_a_tool(f, &w.task, &mut runtime).await?;
        for sql in [
            "UPDATE users SET disabled_at = CURRENT_TIMESTAMP WHERE id = $1",
            "DELETE FROM sessions WHERE user_id = $1",
        ] {
            sqlx::query(sql).bind(w.person).execute(&f.pool).await?;
        }
        let made = creates(f);
        f.restart().await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.task).await? {
            wrong.push("the run's sandbox went on after the start".into());
        }
        wrong.extend(still_goes(f, &w.task, made).await?);
        wrong.extend(ended_in_order(f, &w.task).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
/// Someone posts while the person is off. On again, their agent isn't woken for it by itself; the next post wakes it, and
/// it can read both.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_on_again_the_channel_s_next_post_wakes_their_agent(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (administrator, admin) = f.admin().await?;
        let (person, cookie) = f.member(EMAIL).await?;
        let mut agent = Agent::new(f, person.id, "Pricing analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&agent, "member")]).await?;
        let path = format!("/api/v1/channels/{id}/members/user/{}", administrator.id);
        let role = Some(json!({"role": "member"}));
        let (status, joined) = support::call(f, Method::PUT, &path, &cookie, (role, None)).await?;
        assert_eq!(status, 200, "{joined}");
        let mut w = World {
            admin: admin.clone(),
            person: person.id,
            cookie,
            task: agent.id.clone(),
        };
        // Before: a post wakes it, and it reads up to there.
        post(f, &admin, &id, text("What did we charge last year?"), None).await?;
        agent.woken(f, &id, 0).await?;
        agent.start(f).await?;
        let read = agent.read(f, &id, 0).await?.into_iter().max().unwrap_or(0);
        agent.end(f).await?;

        w.off(f).await?;
        let missed = post(f, &admin, &id, text("And this year?"), None).await?;
        passes(f).await?;
        w.on_again(f).await?;
        let made = creates(f);
        f.gateway.channel_wakes_now().await?;
        passes(f).await?;
        let mut wrong = Vec::new();
        if creates(f) > made {
            wrong.push("a sandbox started by itself".into());
        }
        if let Ok(Some((words, _))) = agent.wake(f, QUIET).await {
            wrong.push(format!("it was woken for what it missed: {words}"));
            // Its run goes by, so it can't hold up the next post's wake.
            agent.start(f).await?;
            agent.end(f).await?;
        }

        let next = post(f, &admin, &id, text("Who can answer this?"), None).await?;
        f.gateway.channel_wakes_now().await?;
        let started = Instant::now();
        while !has_sandbox(f, &agent.id).await? && started.elapsed() < liveness() {
            passes(f).await?;
        }
        if has_sandbox(f, &agent.id).await? {
            agent.runtime = Some(f.runtime_of_sandbox(&agent.id).await?);
            match agent.wake(f, channel_agent::WAKE).await {
                Ok(Some((_, wake))) if wake.channel.as_str() == id => {
                    agent.start(f).await?;
                    let seen = agent.read(f, &id, read).await?;
                    if !seen.contains(&missed) || !seen.contains(&next) {
                        wrong.push(format!("it reads {seen:?}, not {missed} and {next}"));
                    }
                }
                other => wrong.push(format!("the next post didn't wake it: {other:?}")),
            }
        } else {
            wrong.push("the next post started no sandbox".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// The person leads an agent team: the helper's task, its first turn not stored, as after a send that failed, so that
/// the next pass over the teams sends it.
async fn a_helper_s_turn_is_due(f: &Fixture, w: &World) -> Result<(ConversationId, Runtime)> {
    let lead = f.runtime_for(&w.task).await?;
    f.gateway
        .events()
        .append(&w.task, support::started(1, "r-1")?)
        .await?;
    let token = f.started_sandbox_token(&w.task).await?;
    let response = f
        .client
        .post(f.url("/runtime/teams/members"))
        .bearer_auth(token.expose_secret())
        .header("idempotency-key", "c-1")
        .header("x-tqa-run-id", "r-1")
        .json(&json!({
            "role": "researcher", "workspace": "own_copy",
            "brief": {"objective": "Find the Q3 revenue by region.", "output": "A table.",
                      "boundaries": "Don't edit the reports."},
        }))
        .send()
        .await?;
    let status = response.status();
    let started: Value = response.json().await?;
    assert_eq!(status, 201, "{started}");
    let helper: ConversationId = started["member"]["conversation"]
        .as_str()
        .ok_or("the helper")?
        .parse()?;
    let begun = Instant::now();
    while states(f, &helper).await?.is_empty() {
        assert!(begun.elapsed() < liveness(), "no first turn");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for sql in [
        "DELETE FROM idempotency WHERE conversation_id = $1::uuid",
        "UPDATE agent_team_members SET state = 'starting' WHERE conversation_id = $1::uuid",
    ] {
        sqlx::query(sql)
            .bind(helper.as_str())
            .execute(&f.pool)
            .await?;
    }
    Ok((helper, lead))
}

// TEST: GW-I-444
/// The helper's turn has its team's row and needs the person's, while the switching off has the person's and needs the
/// team's. Whoever comes first, the other must wait without holding what the first one needs.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_switching_off_a_lead_s_person_never_deadlocks_with_a_helper_s_turn(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[agent_teams]\nenabled = true\n",
        async |f| {
            let w = world(f).await?;
            let (helper, _lead) = a_helper_s_turn_is_due(f, &w).await?;
            // Only this test's own pass sends it.
            f.gateway.agent_teams_hold(true);
            let held = hold_sign_ins(&f.pool, w.person).await?;
            let turn = async {
                until_waiting(&f.pool, 1).await?;
                f.gateway.reconcile_agent_teams_now().await?;
                Ok::<_, Box<dyn std::error::Error>>(())
            };
            let release = async {
                until_waiting(&f.pool, 2).await?;
                tokio::time::sleep(DEADLOCK_LOOKED_FOR).await;
                held.rollback().await?;
                Ok::<_, Box<dyn std::error::Error>>(())
            };
            let (off, turn, release) = tokio::join!(w.ask_to_switch(f, true), turn, release);
            release?;
            let mut wrong = Vec::new();
            let (status, answer) = off?;
            if status != 200 {
                wrong.push(format!("switching them off answered {status}: {answer}"));
            }
            if let Err(error) = turn {
                wrong.push(format!("the pass over the teams failed: {error}"));
            }
            let left = states(f, &helper).await?;
            if left
                .iter()
                .any(|state| state != "cancelled" && state != "failed")
            {
                wrong.push(format!("the helper's turn stays: {left:?}"));
            }
            none_went_on(&wrong);
            Ok(())
        },
    ))
    .await
}

/// Switches the lead's person off; while that waits in the middle of its transaction, `ask` sends a request that stores
/// something for their team, and comes to wait too. Then both go on: the request's status, when neither broke the other.
async fn at_the_same_instant(
    pool: PgPool,
    ask: impl Fn(&Fixture, &World, &str) -> reqwest::RequestBuilder,
) -> Result<u16> {
    let answered = std::sync::Mutex::new(None);
    Box::pin(support::run_configured(
        pool,
        None,
        "[agent_teams]\nenabled = true\n",
        async |f| {
            let w = world(f).await?;
            let (_helper, _lead) = a_helper_s_turn_is_due(f, &w).await?;
            f.gateway.agent_teams_hold(true);
            let token = f.started_sandbox_token(&w.task).await?;
            let request = ask(f, &w, token.expose_secret());
            let held = hold_sign_ins(&f.pool, w.person).await?;
            let request = async {
                until_waiting(&f.pool, 1).await?;
                let response = request.send().await?;
                Ok::<_, Box<dyn std::error::Error>>((
                    response.status().as_u16(),
                    response.text().await?,
                ))
            };
            let release = async {
                until_waiting(&f.pool, 2).await?;
                tokio::time::sleep(DEADLOCK_LOOKED_FOR).await;
                held.rollback().await?;
                Ok::<_, Box<dyn std::error::Error>>(())
            };
            let (off, request, release) = tokio::join!(w.ask_to_switch(f, true), request, release);
            release?;
            let mut wrong = Vec::new();
            let (status, answer) = off?;
            if status != 200 {
                wrong.push(format!("switching them off answered {status}: {answer}"));
            }
            let (status, answer) = request?;
            if status >= 500 {
                wrong.push(format!("the team's request answered {status}: {answer}"));
            }
            none_went_on(&wrong);
            *answered.lock().map_err(|_| "the answer")? = Some(status);
            Ok(())
        },
    ))
    .await?;
    let status = answered.into_inner().map_err(|_| "the answer")?;
    status.ok_or_else(|| "no answer".into())
}

/// The lead's run calls `path` of its team's.
fn lead_s_call(f: &Fixture, token: &str, path: &str, body: &Value) -> reqwest::RequestBuilder {
    f.client
        .post(f.url(path))
        .bearer_auth(token)
        .header("idempotency-key", "c-2")
        .header("x-tqa-run-id", "r-1")
        .json(body)
}

// TEST: GW-I-444
/// The lead's call holds its team's row and stores its answer under the person, whose row the switching off holds.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_switching_off_a_lead_s_person_never_deadlocks_with_its_done(
    pool: PgPool,
) -> TestResult {
    let status = at_the_same_instant(pool, |f, _, token| {
        let body = json!({"summary": "The table is ready."});
        lead_s_call(f, token, "/runtime/teams/done", &body)
    })
    .await?;
    assert_eq!(status, 401, "the call comes after the switching off");
    Ok(())
}

// TEST: GW-I-444
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_switching_off_a_lead_s_person_never_deadlocks_with_its_message(
    pool: PgPool,
) -> TestResult {
    let status = at_the_same_instant(pool, |f, _, token| {
        let body = json!({"type": "decision", "text": "Use the second table."});
        lead_s_call(f, token, "/runtime/teams/messages", &body)
    })
    .await?;
    assert_eq!(status, 401, "the call comes after the switching off");
    Ok(())
}

// TEST: GW-I-444
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_switching_off_a_lead_s_person_never_deadlocks_with_its_stop_of_a_helper(
    pool: PgPool,
) -> TestResult {
    let status = at_the_same_instant(pool, |f, _, token| {
        let path = "/runtime/teams/members/researcher/stop";
        lead_s_call(f, token, path, &json!({"reason": "Not needed."}))
    })
    .await?;
    assert_eq!(status, 401, "the call comes after the switching off");
    Ok(())
}

// TEST: GW-I-444
/// The person's own Stop comes while the switching off holds their row: the switching off has it and waits for their
/// sign-ins, and the Stop waits for it in its own transaction. The Stop takes the person's row before the team's, as
/// the switching off does, so it waits until that is over; the other way round each would hold what the other wants.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_their_own_stop_while_the_switching_off_holds_their_row_waits_for_it(
    pool: PgPool,
) -> TestResult {
    const OFF_WAITS: &str = "DELETE FROM sessions WHERE user_id%";
    Box::pin(support::run_configured(
        pool,
        None,
        "[agent_teams]\nenabled = true\n",
        async |f| {
            let w = world(f).await?;
            let (_helper, _lead) = a_helper_s_turn_is_due(f, &w).await?;
            f.gateway.agent_teams_hold(true);
            // They were on the page a moment ago, so their sign-in has nothing to write when the Stop comes.
            let (me, _) =
                support::call(f, Method::GET, "/api/v1/auth/me", &w.cookie, (None, None)).await?;
            assert_eq!(me, 200, "they are signed in");
            let held = hold_sign_ins(&f.pool, w.person).await?;
            let stop = async {
                until_this_waits(&f.pool, OFF_WAITS).await?;
                let path = format!("/api/v1/conversations/{}/team/stop", w.task);
                let key = Uuid::now_v7().to_string();
                support::call(f, Method::POST, &path, &w.cookie, (None, Some(&key))).await
            };
            let release = async {
                until_this_waits(&f.pool, OFF_WAITS).await?;
                // The Stop is in its transaction, and waits.
                until_another_waits(&f.pool, OFF_WAITS).await?;
                held.rollback().await?;
                Ok::<_, Box<dyn std::error::Error>>(())
            };
            let (off, stop, release) = tokio::join!(w.ask_to_switch(f, true), stop, release);
            release?;
            let mut wrong = Vec::new();
            let (status, answer) = off?;
            if status != 200 {
                wrong.push(format!("switching them off answered {status}: {answer}"));
            }
            let (status, answer) = stop?;
            if !matches!(status, 202 | 409) {
                wrong.push(format!("their Stop answered {status}: {answer}"));
            }
            none_went_on(&wrong);
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-444
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_switching_a_person_off_never_deadlocks_with_a_channel_s_deletion(
    pool: PgPool,
) -> TestResult {
    a_deletion_in_the_same_instant(pool, false, false).await
}

// TEST: GW-I-444
/// The case above shows the order of the marks; this one, the deletion's (GW-I-463).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_channel_s_deletion_takes_its_messages_in_order(pool: PgPool) -> TestResult {
    a_deletion_in_the_same_instant(pool, true, false).await
}

// TEST: GW-I-488
/// The case above with the two messages stamped against their order, as two posts at once leave them: the cascade
/// then begins at the later one, and only the deletion's own lock in their order keeps it from a deadlock.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_488_a_channel_s_deletion_takes_messages_posted_at_once_in_order(
    pool: PgPool,
) -> TestResult {
    a_deletion_in_the_same_instant(pool, true, true).await
}
