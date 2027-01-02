//! GW-I-682 (ADR-0042 section 9; decided on 27 Dec 2026): a task that asked another one has ended its turn to wait, as
//! `send_to_task` tells it to. When no answer can come it is told so once, from the other task, as for an answer that was
//! refused (GW-I-471): the other one's run fails or is stopped, its environment doesn't start, or its person cancels the
//! question while it waits. Before, it waited for good, and its person with it. One that has its answer is told nothing.
//!
//! Told is withdrawn, not told stays: a question whose asker heard that no answer comes never goes later. One that only
//! waits behind another run that fails still goes (GW-I-677), and one whose run ended without an answer may be answered
//! later, so nobody is told.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::{
    ClientFrame, ConversationId, ErrorCode, Event, RunId, SandboxState, ServerFrame, TurnOrigin,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);
const QUESTION: &str = "How many oak chairs do we have?";

fn event(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

/// `from`'s agent sends `to` a message.
async fn sends(
    f: &Fixture,
    (from, to): (&ConversationId, &ConversationId),
    (text, key): (&str, &str),
) -> TestResult {
    let token = f.backend.token(from).ok_or("no token")?;
    let sent = f
        .client
        .post(f.url(&format!("/runtime/tasks/{to}/messages")))
        .bearer_auth(token.expose_secret())
        .header("Idempotency-Key", key)
        .json(&json!({"text": text, "attachments": []}))
        .send()
        .await?;
    assert_eq!(sent.status(), 200, "{}", sent.text().await?);
    Ok(())
}

/// The person's two tasks, the shop's with its runtime, and the person's session.
struct Two {
    shop: ConversationId,
    warehouse: tqa_gateway::Conversation,
    asking: Runtime,
    cookie: String,
}

async fn two(f: &Fixture) -> Result<Two> {
    let (owner, cookie) = f.admin().await?;
    let shop = f.gateway.create_for_user(owner.id, "Shop", "local").await?;
    let warehouse = f
        .gateway
        .create_for_user(owner.id, "Warehouse", "local")
        .await?;
    let asking = f.runtime(&shop).await?;
    Ok(Two {
        shop: shop.id,
        warehouse,
        asking,
        cookie,
    })
}

/// The warehouse's run takes the question, as its runtime journals it (sequences 1 and 2).
async fn takes(f: &Fixture, two: &Two, runtime: &mut Runtime) -> Result<RunId> {
    let ClientFrame::UserMessage { text, origin, .. } = runtime.action().await? else {
        return Err("expected the question".into());
    };
    let run_id: RunId = "r-1".parse()?;
    let asked = Event::MessageUser {
        text,
        attachments: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin,
    };
    runtime.send(&event(1, asked)).await?;
    let started = Event::RunStarted {
        run_id: run_id.clone(),
    };
    runtime.send(&event(2, started)).await?;
    f.until_sequence(&two.warehouse.id, 2).await?;
    Ok(run_id)
}

fn failed(run_id: RunId) -> Event {
    Event::RunFailed {
        run_id,
        code: ErrorCode::ProviderError,
        reason: "http 500".into(),
        provider_message: None,
        too_long: None,
        failure: None,
        provider_code: None,
    }
}

/// The run's end at its time limit.
fn out_of_time(run_id: RunId) -> Event {
    Event::RunFailed {
        run_id,
        code: ErrorCode::Budget,
        reason: "budget.wall_clock".into(),
        provider_message: None,
        too_long: None,
        failure: None,
        provider_code: None,
    }
}

/// The shop's task is told once: from the warehouse's, that it can't answer, and which question.
async fn told_once(two: &mut Two, why: &str) -> TestResult {
    let turn = two.asking.try_action(support::liveness()).await?;
    let Some(ClientFrame::UserMessage { text, origin, .. }) = turn else {
        return Err(format!("{why}: the task that asked waits for good ({turn:?})").into());
    };
    let Some(TurnOrigin::Task { task, hop, .. }) = origin.as_deref() else {
        return Err(format!("{why}: not from the other task: {origin:?}").into());
    };
    assert_eq!((task, *hop), (&two.warehouse.id, 2), "{why}");
    let opening = format!("Task \"Warehouse\" ({}) can't answer", two.warehouse.id);
    assert!(text.starts_with(&opening), "{why}: {text}");
    assert!(text.ends_with(QUESTION), "{why}, which question: {text}");
    assert!(
        two.asking.try_action(QUIET).await?.is_none(),
        "{why}: told twice"
    );
    Ok(())
}

// TEST: GW-I-682
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_told_when_the_other_tasks_run_fails(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        let run = takes(f, &two, &mut runtime).await?;
        runtime.send(&event(3, failed(run))).await?;
        told_once(&mut two, "its run failed").await
    }))
    .await
}

// TEST: GW-I-682
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_told_when_the_other_tasks_run_ends_at_its_time_limit(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        let run = takes(f, &two, &mut runtime).await?;
        runtime.send(&event(3, out_of_time(run))).await?;
        told_once(&mut two, "its run ended at its time limit").await
    }))
    .await
}

// TEST: GW-I-682
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_told_when_the_other_tasks_run_is_stopped(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        let run_id = takes(f, &two, &mut runtime).await?;
        runtime
            .send(&event(
                3,
                Event::RunCancelled {
                    run_id,
                    cause: None,
                },
            ))
            .await?;
        told_once(&mut two, "its run was stopped").await
    }))
    .await
}

// TEST: GW-I-682
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_told_when_the_other_task_never_starts(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        f.backend.fail_create.store(true, Ordering::SeqCst);
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        told_once(&mut two, "its environment didn't start").await?;
        // Told is over: the question failed, waits no more, and doesn't go with the next start.
        let path = format!("/api/v1/conversations/{}/messages", two.warehouse.id);
        let listed: Value = f
            .get(&format!("{path}/queued"), &two.cookie)
            .await?
            .json()
            .await?;
        let items = listed["items"].as_array().ok_or("items")?;
        assert!(
            items.iter().all(|item| item["state"] == "dropped"),
            "the question still waits: {items:?}"
        );
        f.backend.fail_create.store(false, Ordering::SeqCst);
        let body = json!({"text": "Good morning."});
        let sent = f.action(&path, &two.cookie, Some("m-1"), &body).await?;
        assert_eq!(sent.status(), 202);
        let mut runtime = f.runtime(&two.warehouse).await?;
        let Some(ClientFrame::UserMessage { text, .. }) =
            runtime.try_action(support::liveness()).await?
        else {
            return Err("the person's message didn't go".into());
        };
        assert_eq!(text, "Good morning.");
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "the withdrawn question went after all"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-682
/// A page opened after the start was given up on looks at the last turn alone: the question, though its sender is told, must
/// not hide that the person's own message wasn't sent.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_a_page_opened_later_is_told_of_the_failed_start(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        f.backend.fail_create.store(true, Ordering::SeqCst);
        let path = format!("/api/v1/conversations/{}/messages", two.warehouse.id);
        let body = json!({"text": "Good morning."});
        let sent = f.action(&path, &two.cookie, Some("m-1"), &body).await?;
        assert_eq!(sent.status(), 202);
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        told_once(&mut two, "its environment didn't start").await?;
        let page = f.stream(&two.warehouse.id, &two.cookie, 0).await?;
        assert_eq!(page.initial, SandboxState::Failed, "the page says nothing");
        Ok(())
    }))
    .await
}

// TEST: GW-I-682
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_told_when_its_person_cancels_the_question(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        let run_id = "r-0".parse()?;
        runtime
            .send(&event(1, Event::RunStarted { run_id }))
            .await?;
        f.until_sequence(&two.warehouse.id, 1).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        let path = format!("/api/v1/conversations/{}/messages/queued", two.warehouse.id);
        let listed: Value = f.get(&path, &two.cookie).await?.json().await?;
        let id = listed["items"][0]["id"]
            .as_str()
            .ok_or("the question isn't listed")?;
        let path = format!("{path}/{id}");
        let (status, _) =
            support::call(f, Method::DELETE, &path, &two.cookie, (None, None)).await?;
        assert!(status < 300, "{status}");
        told_once(&mut two, "its person cancelled the question").await
    }))
    .await
}

// TEST: GW-I-682
/// Green before the rule too: the answer is there, so a failure after it is nothing the shop's task waits for.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_nothing_is_told_once_the_answer_went(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        let run = takes(f, &two, &mut runtime).await?;
        sends(f, (&two.warehouse.id, &two.shop), ("Nine.", "a-1")).await?;
        let Some(ClientFrame::UserMessage { text, .. }) =
            two.asking.try_action(support::liveness()).await?
        else {
            return Err("the answer didn't come".into());
        };
        assert!(text.contains("Nine."), "{text}");
        // The shop's run on the answer comes and goes, so that nothing holds a further turn back.
        for (seq, event_) in [
            (
                1,
                Event::RunStarted {
                    run_id: "s-1".parse()?,
                },
            ),
            (
                2,
                Event::RunCompleted {
                    run_id: "s-1".parse()?,
                },
            ),
        ] {
            two.asking.send(&event(seq, event_)).await?;
        }
        f.until_sequence(&two.shop, 2).await?;
        runtime.send(&event(3, failed(run))).await?;
        f.until_sequence(&two.warehouse.id, 3).await?;
        assert!(two.asking.try_action(QUIET).await?.is_none());
        Ok(())
    }))
    .await
}

// TEST: GW-I-682
/// The answer is stored as the shop's turn before the call that sent it is recorded. A run that ends between the two, here
/// the record is taken away, has the shop's task told the answer alone.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_an_answer_whose_call_isnt_recorded_yet_counts(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        let run = takes(f, &two, &mut runtime).await?;
        sends(f, (&two.warehouse.id, &two.shop), ("Nine.", "a-1")).await?;
        let taken = sqlx::query("DELETE FROM idempotency WHERE route = $1")
            .bind(format!(
                "POST /runtime/tasks/{}/messages as {}",
                two.shop, two.warehouse.id
            ))
            .execute(&f.pool)
            .await?;
        assert_eq!(taken.rows_affected(), 1, "control: the call's record");
        let Some(ClientFrame::UserMessage { text, .. }) =
            two.asking.try_action(support::liveness()).await?
        else {
            return Err("the answer didn't come".into());
        };
        assert!(text.contains("Nine."), "{text}");
        for (seq, ended) in [(1, false), (2, true)] {
            let run_id = "s-1".parse()?;
            let one = if ended {
                Event::RunCompleted { run_id }
            } else {
                Event::RunStarted { run_id }
            };
            two.asking.send(&event(seq, one)).await?;
        }
        f.until_sequence(&two.shop, 2).await?;
        runtime.send(&event(3, failed(run))).await?;
        f.until_sequence(&two.warehouse.id, 3).await?;
        assert!(
            two.asking.try_action(QUIET).await?.is_none(),
            "told both the answer and that none comes"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-682
/// The question waits behind another run of the warehouse's, which ends at its time limit: nobody is told, as it goes
/// next. Only when its own run fails is the shop's task told, once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_a_question_that_only_waited_goes_next_and_nobody_is_told(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        let before: RunId = "r-0".parse()?;
        let started = Event::RunStarted {
            run_id: before.clone(),
        };
        runtime.send(&event(1, started)).await?;
        f.until_sequence(&two.warehouse.id, 1).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        runtime.send(&event(2, out_of_time(before))).await?;
        f.until_sequence(&two.warehouse.id, 2).await?;
        assert!(
            two.asking.try_action(QUIET).await?.is_none(),
            "told, though the question still goes"
        );
        let Some(ClientFrame::UserMessage { text, .. }) =
            runtime.try_action(support::liveness()).await?
        else {
            return Err("the question was lost with the run before it".into());
        };
        assert!(text.contains(QUESTION), "{text}");
        let run_id: RunId = "r-1".parse()?;
        let asked = Event::MessageUser {
            text,
            attachments: Vec::new(),
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: Some(Box::new(TurnOrigin::Task {
                task: two.shop.clone(),
                title: "Shop".into(),
                hop: 1,
            })),
        };
        runtime.send(&event(3, asked)).await?;
        let started = Event::RunStarted {
            run_id: run_id.clone(),
        };
        runtime.send(&event(4, started)).await?;
        runtime.send(&event(5, failed(run_id))).await?;
        told_once(&mut two, "its own run failed").await
    }))
    .await
}

// TEST: GW-I-682
/// Green before the rule too: the other task's run ends well and says nothing to the shop's. It may still answer.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_682_nothing_is_told_when_the_run_ends_without_an_answer(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut two = two(f).await?;
        let mut runtime = f.runtime(&two.warehouse).await?;
        sends(f, (&two.shop, &two.warehouse.id), (QUESTION, "q-1")).await?;
        let run_id = takes(f, &two, &mut runtime).await?;
        runtime
            .send(&event(3, Event::RunCompleted { run_id }))
            .await?;
        f.until_sequence(&two.warehouse.id, 3).await?;
        assert!(two.asking.try_action(QUIET).await?.is_none());
        Ok(())
    }))
    .await
}
