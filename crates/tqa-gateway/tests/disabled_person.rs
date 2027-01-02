//! GW-I-444: switching a person off stops their agents. Their sign-ins, API tokens and agent teams end at once
//! (GW-I-046, GW-I-108); so must their ordinary tasks: a run in progress ends with its sandbox and its model calls, and
//! nothing that was waiting or comes later (a held message, a turn queued for a slot, a watcher's wake, another task's
//! message, a channel's wake) starts a turn. The tasks and their workspaces stay, nobody else's task is touched, and
//! switching the person on again starts nothing by itself.
//!
//! Each case lists everything that went on, not just the first thing.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::{Agent, channel, post, text};
use reqwest::Method;
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use support::{
    Fixture, TestResult, liveness,
    runtime::{Runtime, expected_turn},
};
use tqa_testkit::{FakeModelServer, Script, Scripted};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);

fn lifecycle(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

/// The administrator's cookie, and a person with theirs.
async fn people(f: &Fixture) -> Result<(String, tqa_gateway::User, String)> {
    let (_, admin) = f.admin().await?;
    let (person, cookie) = f.member("person@example.com").await?;
    Ok((admin, person, cookie))
}

/// The administrator switches `person` off, as Settings does.
async fn switch_off(f: &Fixture, admin: &str, person: Uuid) -> TestResult {
    switch(f, admin, person, true).await
}

async fn switch(f: &Fixture, admin: &str, person: Uuid, disabled: bool) -> TestResult {
    let (status, answer) = support::call(
        f,
        Method::PATCH,
        &format!("/api/v1/users/{person}"),
        admin,
        (Some(json!({"disabled": disabled})), None),
    )
    .await?;
    assert_eq!((status, &answer["disabled"]), (200, &json!(disabled)));
    Ok(())
}

/// Starts `run-1` in the task, its first event.
async fn start_run(f: &Fixture, id: &ConversationId, runtime: &mut Runtime) -> TestResult {
    let run_id = "run-1".parse()?;
    runtime
        .send(&lifecycle(1, Event::RunStarted { run_id }))
        .await?;
    f.until_sequence(id, 1).await
}

/// Ends `run-1` as its runtime would, if the runtime still has its link: one whose sandbox ended has none.
async fn end_run(runtime: &mut Runtime) -> TestResult {
    let run_id = "run-1".parse()?;
    let _ended_already = runtime
        .send(&lifecycle(2, Event::RunCompleted { run_id }))
        .await;
    Ok(())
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

/// Whether the task's sandbox ends (bounded).
async fn sandbox_ends(f: &Fixture, id: &ConversationId) -> Result<bool> {
    let started = std::time::Instant::now();
    while started.elapsed() < liveness() {
        if !f.backend.list_conversations().await?.contains(id) {
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(false)
}

/// Passes of the admission queue, so a turn that may start does.
async fn passes(f: &Fixture) -> TestResult {
    for _ in 0..10 {
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// How many turns whose key starts with `prefix` the gateway stored for the task.
async fn turns(f: &Fixture, id: &ConversationId, prefix: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND starts_with(key, $2) \
         AND queued_frame IS NOT NULL",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .bind(prefix)
    .fetch_one(&f.pool)
    .await?)
}

/// The message of `cookie`'s person to their task, accepted.
async fn message(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let key = Uuid::now_v7().to_string();
    let (status, answer) = support::call(
        f,
        Method::POST,
        &format!("/api/v1/conversations/{id}/messages"),
        cookie,
        (Some(json!({"text": text})), Some(&key)),
    )
    .await?;
    assert_eq!(status, 202, "{answer}");
    Ok(())
}

/// The task whose sandbox holds `token` sends `target` a message with its `send_to_task`.
async fn message_task(
    f: &Fixture,
    token: &SecretString,
    target: &ConversationId,
) -> Result<(u16, Value)> {
    let response = f
        .client
        .post(f.url(&format!("/runtime/tasks/{target}/messages")))
        .bearer_auth(token.expose_secret())
        .header("Idempotency-Key", "call-1")
        .json(&json!({"text": "A quote for 3 chairs, please.", "attachments": []}))
        .send()
        .await?;
    let status = response.status().as_u16();
    Ok((
        status,
        serde_json::from_str(&response.text().await?).unwrap_or_default(),
    ))
}

/// A model server good for a few calls, and the route `local` to it. The route's key is [`model_key`]'s.
async fn model() -> Result<(FakeModelServer, tqa_llm::Registry)> {
    let script = Script::new(vec![Scripted::Text("ok".into())]);
    let server = FakeModelServer::start(vec![script; 4], Arc::new(tqa_llm::TokioSleeper)).await?;
    let registry = tqa_llm::Registry::from_toml(&format!(
        "[[routes]]\nname='local'\nprotocol='openai_chat'\nbase_url='{}'\nmodel='m'\nauth={{kind='bearer'}}\n\
         key_ref='secrets/local'\n",
        server.base_url()
    ))?;
    Ok((server, registry))
}

async fn model_key(f: &Fixture) -> TestResult {
    f.gateway
        .secret_store()
        .put(
            &"secrets/local".parse()?,
            "synthetic-provider".to_owned().into(),
        )
        .await?;
    Ok(())
}

/// A workspace of the colleague's that `person` may write in, and a task of each there: the colleague's, the person's.
async fn shared_workspace(
    f: &Fixture,
    (colleague, person): (&str, &str),
    person_id: Uuid,
) -> Result<(ConversationId, ConversationId)> {
    let body = Some(json!({"name": "Shared files"}));
    let (status, made) = support::call(
        f,
        Method::POST,
        "/api/v1/workspaces",
        colleague,
        (body, None),
    )
    .await?;
    assert_eq!(status, 201, "{made}");
    let workspace = made["id"].as_str().ok_or("workspace")?;
    let (status, shared) = support::call(
        f,
        Method::PUT,
        &format!("/api/v1/workspaces/{workspace}/shares/{person_id}"),
        colleague,
        (Some(json!({"access": "write"})), None),
    )
    .await?;
    assert_eq!(status, 200, "{shared}");
    let mut tasks = Vec::new();
    for cookie in [colleague, person] {
        let key = Uuid::now_v7().to_string();
        let (status, task) = support::call(
            f,
            Method::POST,
            "/api/v1/conversations",
            cookie,
            (
                Some(json!({"title": "Task", "model_route": "local", "workspace_id": workspace})),
                Some(&key),
            ),
        )
        .await?;
        assert_eq!(status, 201, "{task}");
        tasks.push(task["id"].as_str().ok_or("task")?.parse()?);
    }
    let theirs = tasks.pop().ok_or("the person's task")?;
    Ok((tasks.pop().ok_or("the colleague's task")?, theirs))
}

async fn model_call(f: &Fixture, token: &SecretString) -> Result<u16> {
    Ok(f.client
        .post(f.url("/relay/r/local/chat/completions"))
        .bearer_auth(token.expose_secret())
        .json(&json!({"messages": [{"role": "user", "content": "hi"}], "stream": true}))
        .send()
        .await?
        .status()
        .as_u16())
}

fn none_went_on(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "after the person was switched off: {wrong:#?}"
    );
}

// TEST: GW-I-444
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_switched_off_person_s_run_ends_with_its_sandbox_and_model_calls(
    pool: PgPool,
) -> TestResult {
    let (_server, registry) = model().await?;
    Box::pin(support::run_configured(
        pool,
        Some(registry),
        "",
        async |f| {
            let (admin, person, _) = people(f).await?;
            model_key(f).await?;
            let task = f.conversation(person.id).await?;
            let mut runtime = f.runtime(&task).await?;
            start_run(f, &task.id, &mut runtime).await?;
            let token = f.started_sandbox_token(&task.id).await?;
            assert_eq!(model_call(f, &token).await?, 200, "before, the run works");

            switch_off(f, &admin, person.id).await?;
            let mut wrong = Vec::new();
            // At once, as their sign-ins and API tokens: not only when the sandbox has gone.
            let status = model_call(f, &token).await?;
            if status != 401 {
                wrong.push(format!("the run's next model call answered {status}"));
            }
            if !sandbox_ends(f, &task.id).await? {
                wrong.push("the run's sandbox stayed".into());
            }
            let kept: (String, String) = sqlx::query_as(
                "SELECT c.state, w.state FROM conversations c JOIN workspaces w ON w.id = c.workspace_id \
                 WHERE c.id = $1",
            )
            .bind(Uuid::parse_str(task.id.as_str())?)
            .fetch_one(&f.pool)
            .await?;
            if kept != ("active".into(), "ready".into()) {
                wrong.push(format!("the task and its workspace didn't stay: {kept:?}"));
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
async fn gw_i_444_a_switched_off_person_s_watcher_ends_and_wakes_nothing(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (admin, person, _) = people(f).await?;
        let task = f.conversation(person.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let started = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "watch-the-inbox".into(),
        };
        runtime.send(&lifecycle(1, started)).await?;
        f.until_sequence(&task.id, 1).await?;

        switch_off(f, &admin, person.id).await?;
        let creates = f.backend.creates.load(Ordering::SeqCst);
        // The watcher prints: its runtime says so, if it still has its link.
        let woke = Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec!["Alice: are you there?".into()],
            left_out: 0,
            exit: None,
        };
        let _ended_already = runtime.send(&lifecycle(2, woke)).await;
        let mut wrong = Vec::new();
        if let Some(text) = next_turn(&mut runtime).await {
            wrong.push(format!("the watcher's wake went out as a turn: {text}"));
        }
        if !sandbox_ends(f, &task.id).await? {
            wrong.push("the watcher's sandbox stayed".into());
        }
        // Nor may the sandbox's end tell the task to start its watcher again (GW-I-428).
        passes(f).await?;
        for prefix in ["watcher-wake:", "watchers-ended:"] {
            let stored = turns(f, &task.id, prefix).await?;
            if stored > 0 {
                wrong.push(format!("{stored} turns stored under {prefix}"));
            }
        }
        if f.backend.creates.load(Ordering::SeqCst) > creates {
            wrong.push("a new sandbox started".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_message_waiting_behind_a_run_starts_nothing(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (admin, person, cookie) = people(f).await?;
        let task = f.conversation(person.id).await?;
        let mut runtime = f.runtime(&task).await?;
        start_run(f, &task.id, &mut runtime).await?;
        message(f, &cookie, &task.id, "then send the report to everyone").await?;

        switch_off(f, &admin, person.id).await?;
        let creates = f.backend.creates.load(Ordering::SeqCst);
        end_run(&mut runtime).await?;
        let mut wrong = Vec::new();
        if let Some(text) = next_turn(&mut runtime).await {
            wrong.push(format!("the waiting message went out: {text}"));
        }
        passes(f).await?;
        if f.backend.creates.load(Ordering::SeqCst) > creates {
            wrong.push("a new sandbox started for the waiting message".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_another_task_s_message_on_its_way_starts_nothing(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (admin, person, _) = people(f).await?;
        let sender = f.conversation(person.id).await?;
        let target = f.conversation(person.id).await?;
        let _sending = f.runtime(&sender).await?;
        let mut runtime = f.runtime(&target).await?;
        // The target is busy, so the message waits.
        start_run(f, &target.id, &mut runtime).await?;
        let token = f.started_sandbox_token(&sender.id).await?;
        let (status, answer) = message_task(f, &token, &target.id).await?;
        assert_eq!(status, 200, "{answer}");

        switch_off(f, &admin, person.id).await?;
        let creates = f.backend.creates.load(Ordering::SeqCst);
        end_run(&mut runtime).await?;
        let mut wrong = Vec::new();
        if let Some(text) = next_turn(&mut runtime).await {
            wrong.push(format!("the other task's message went out: {text}"));
        }
        passes(f).await?;
        if f.backend.creates.load(Ordering::SeqCst) > creates {
            wrong.push("a new sandbox started for the other task's message".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_switched_off_person_s_task_messages_no_other(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (admin, person, _) = people(f).await?;
        let sender = f.conversation(person.id).await?;
        let target = f.conversation(person.id).await?;
        let mut runtime = f.runtime(&sender).await?;
        start_run(f, &sender.id, &mut runtime).await?;
        let token = f.started_sandbox_token(&sender.id).await?;

        switch_off(f, &admin, person.id).await?;
        let creates = f.backend.creates.load(Ordering::SeqCst);
        let mut wrong = Vec::new();
        let (status, answer) = message_task(f, &token, &target.id).await?;
        if status != 401 {
            wrong.push(format!("the task's message answered {status}: {answer}"));
        }
        passes(f).await?;
        let stored = turns(f, &target.id, "").await?;
        if stored > 0 {
            wrong.push(format!("{stored} turns stored for the other task"));
        }
        if f.backend.creates.load(Ordering::SeqCst) > creates {
            wrong.push("a sandbox started for the other task".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
/// The administrator's own task has the only slot, so the person's message waits for it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_turn_queued_for_a_slot_never_starts(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[admission]\nslots=1",
        async |f| {
            let (administrator, admin) = f.admin().await?;
            let (person, cookie) = f.member("person@example.com").await?;
            let busy = f.conversation(administrator.id).await?;
            let mut runtime = f.runtime(&busy).await?;
            start_run(f, &busy.id, &mut runtime).await?;
            let task = f.conversation(person.id).await?;
            message(f, &cookie, &task.id, "start when you can").await?;
            passes(f).await?;
            assert!(f.backend.created(&task.id).is_none(), "it waits for a slot");

            switch_off(f, &admin, person.id).await?;
            // The slot comes free: the administrator's own task was never touched, and its runtime still has its link.
            let run_id = "run-1".parse()?;
            runtime
                .send(&lifecycle(2, Event::RunCompleted { run_id }))
                .await?;
            f.until_sequence(&busy.id, 2).await?;
            // The administrator asks for it after the person did. Whoever gets it shows that the queue moved.
            let next = f.conversation(administrator.id).await?;
            message(f, &admin, &next.id, "my next task").await?;
            let started = std::time::Instant::now();
            while f.backend.created(&task.id).is_none() && f.backend.created(&next.id).is_none() {
                assert!(started.elapsed() < liveness(), "nobody got the free slot");
                passes(f).await?;
            }
            let mut wrong = Vec::new();
            if f.backend.created(&task.id).is_some() {
                wrong.push("the queued turn got the slot and a sandbox".to_owned());
            }
            none_went_on(&wrong);
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-444
/// One workspace has one sandbox at a time, so the person's task waits while the colleague's run has it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_colleague_s_run_in_a_shared_workspace_goes_on(pool: PgPool) -> TestResult {
    let (_server, registry) = model().await?;
    Box::pin(support::run_configured(
        pool,
        Some(registry),
        "",
        async |f| {
            let (admin, person, cookie) = people(f).await?;
            let (_, colleague) = f.member("colleague@example.com").await?;
            model_key(f).await?;
            let (ours, theirs) = shared_workspace(f, (&colleague, &cookie), person.id).await?;
            let mut runtime = f.runtime_for(&ours).await?;
            start_run(f, &ours, &mut runtime).await?;
            let token = f.started_sandbox_token(&ours).await?;
            message(f, &cookie, &theirs, "when the files are free").await?;
            passes(f).await?;
            assert!(
                f.backend.created(&theirs).is_none(),
                "it waits for the files"
            );

            switch_off(f, &admin, person.id).await?;
            passes(f).await?;
            let mut wrong = Vec::new();
            let status = model_call(f, &token).await?;
            if status != 200 {
                wrong.push(format!("the colleague's next model call answered {status}"));
            }
            if !f.backend.list_conversations().await?.contains(&ours) {
                wrong.push("the colleague's sandbox ended".into());
            }
            // The colleague's run ends and they go on: nothing else is in line for the files.
            end_run(&mut runtime).await?;
            f.until_sequence(&ours, 2).await?;
            message(f, &colleague, &ours, "and now the summary").await?;
            let next = expected_turn(&mut runtime).await;
            if next.as_deref() != Some("and now the summary") {
                wrong.push(format!("the colleague's next message: {next:?}"));
            }
            passes(f).await?;
            if f.backend.created(&theirs).is_some() {
                wrong.push("the switched-off person's waiting task got the files".into());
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
async fn gw_i_444_a_shared_workspace_they_held_goes_to_the_colleague_who_waits(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (admin, person, cookie) = people(f).await?;
        let (_, colleague) = f.member("colleague@example.com").await?;
        let (ours, theirs) = shared_workspace(f, (&colleague, &cookie), person.id).await?;
        let mut runtime = f.runtime_for(&theirs).await?;
        start_run(f, &theirs, &mut runtime).await?;
        message(f, &colleague, &ours, "when the files are free").await?;
        passes(f).await?;
        assert!(f.backend.created(&ours).is_none(), "it waits for the files");

        // The person's run would go on: only switching them off frees the files.
        switch_off(f, &admin, person.id).await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &theirs).await? {
            wrong.push("the switched-off person's sandbox kept the files".into());
        }
        passes(f).await?;
        if f.backend.created(&ours).is_none() {
            wrong.push("the colleague's task still waits".into());
        } else if expected_turn(&mut f.runtime_for(&ours).await?)
            .await
            .is_none()
        {
            wrong.push("the colleague's message didn't reach its task".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-444
/// The run isn't ended while the person is off, so what goes out afterwards went out because they were switched on.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_switching_them_on_again_starts_nothing_until_they_write(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (admin, person, cookie) = people(f).await?;
        let task = f.conversation(person.id).await?;
        let mut runtime = f.runtime(&task).await?;
        start_run(f, &task.id, &mut runtime).await?;
        message(
            f,
            &cookie,
            &task.id,
            "written before they were switched off",
        )
        .await?;
        switch_off(f, &admin, person.id).await?;
        passes(f).await?;
        let creates = f.backend.creates.load(Ordering::SeqCst);

        switch(f, &admin, person.id, false).await?;
        end_run(&mut runtime).await?;
        let mut wrong = Vec::new();
        if let Some(text) = next_turn(&mut runtime).await {
            wrong.push(format!("the old message went out: {text}"));
            // Its run goes by, so it can't hold up what the person writes now.
            for (seq, event) in [
                (
                    3,
                    Event::RunStarted {
                        run_id: "run-2".parse()?,
                    },
                ),
                (
                    4,
                    Event::RunCompleted {
                        run_id: "run-2".parse()?,
                    },
                ),
            ] {
                runtime.send(&lifecycle(seq, event)).await?;
            }
            f.until_sequence(&task.id, 4).await?;
        }
        passes(f).await?;
        if f.backend.creates.load(Ordering::SeqCst) > creates {
            wrong.push("a sandbox started by itself".into());
        }

        // They sign in and write: their task goes on as before.
        let (_, cookie) = f.login("person@example.com").await?;
        message(f, &cookie, &task.id, "hello again").await?;
        let started = std::time::Instant::now();
        while !f.backend.list_conversations().await?.contains(&task.id) {
            assert!(
                started.elapsed() < liveness(),
                "no sandbox for what they wrote"
            );
            passes(f).await?;
        }
        if f.backend.creates.load(Ordering::SeqCst) > creates {
            runtime = f.runtime_of_sandbox(&task.id).await?;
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
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_444_a_channel_wakes_no_task_of_theirs(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (administrator, admin) = f.admin().await?;
        let (person, cookie) = f.member("person@example.com").await?;
        let mut agent = Agent::new(f, person.id, "Pricing analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&agent, "member")]).await?;
        let (status, joined) = support::call(
            f,
            Method::PUT,
            &format!("/api/v1/channels/{id}/members/user/{}", administrator.id),
            &cookie,
            (Some(json!({"role": "member"})), None),
        )
        .await?;
        assert_eq!(status, 200, "{joined}");
        // Before: the administrator's post wakes it.
        post(f, &admin, &id, text("What did we charge last year?"), None).await?;
        agent.woken(f, &id, 0).await?;
        agent.start(f).await?;
        let read = agent.read(f, &id, 0).await?;
        agent.end(f).await?;

        switch_off(f, &admin, person.id).await?;
        let creates = f.backend.creates.load(Ordering::SeqCst);
        let before = turns(f, &agent.id, "").await?;
        post(f, &admin, &id, text("And this year?"), None).await?;
        let mut wrong = Vec::new();
        // An error is the end of its link, with its sandbox.
        if let Ok(Some((text, _))) = agent.wake(f, channel_agent::QUIET).await {
            wrong.push(format!(
                "the channel woke it after message {read:?}: {text}"
            ));
        }
        passes(f).await?;
        let stored = turns(f, &agent.id, "").await? - before;
        if stored > 0 {
            wrong.push(format!("{stored} turns stored by the channel's wake"));
        }
        if f.backend.creates.load(Ordering::SeqCst) > creates {
            wrong.push("a new sandbox started for the channel's wake".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-637
/// And the end of a run whose person was switched off, which they read once they are on again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_637_a_run_ended_with_its_person_says_so_in_the_history(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (admin, person, cookie) = people(f).await?;
        let id = f.conversation(person.id).await?.id;
        let mut runtime = f.runtime_for(&id).await?;
        start_run(f, &id, &mut runtime).await?;
        switch_off(f, &admin, person.id).await?;
        assert!(sandbox_ends(f, &id).await?);
        f.until_sequence(&id, 2).await?;
        switch(f, &admin, person.id, false).await?;
        drop(cookie);
        let (_, cookie) = f.login("person@example.com").await?;
        let path = format!("/api/v1/conversations/{id}/events?after=1&limit=10");
        let (status, answer) = support::call(f, Method::GET, &path, &cookie, (None, None)).await?;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(
            answer["items"][0]["event"],
            json!({"type": "run.cancelled", "run_id": "run-1", "cause": "account_off"})
        );
        Ok(())
    })
    .await
}
