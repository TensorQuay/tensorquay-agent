//! GW-I-478: the gateway always starts, however many runs are open and however many sandboxes it finds. Until now its
//! start ended with `busy`, and so did every start after it, when more runs were open without a sandbox than
//! `[sandbox] max_live` has places, or when `max_live` had been lowered below the sandboxes that were running. Now a
//! sandbox that exists keeps its place whatever the number, and a run that finds none waits its turn and goes on.
//!
//! The order is the one messages have: first the person with the fewest sandboxes running, then whoever began to wait
//! first. With one place nobody has one running when it is given, so a message sent while three runs wait goes after
//! those three; with two, a person who has nothing running goes before the waiting run of one who has.
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, run_restarting_with};
use tqa_sandbox::SandboxBackend;
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};

const FOUR: &str = "[sandbox]\nmax_live=4";
const ONE: &str = "[sandbox]\nmax_live=1";
const RUN: &str = "open";

/// `event` journaled now: a watcher counts as this sandbox's by its time.
fn now_at(seq: u64, event: Event) -> Result<ServerFrame, time::error::Format> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        event,
    })
}

/// A task whose run has started and has no end, its sandbox live.
async fn open_run(
    f: &Fixture,
    owner: uuid::Uuid,
) -> Result<(ConversationId, support::runtime::Runtime), Box<dyn std::error::Error>> {
    let task = f.conversation(owner).await?;
    let mut runtime = f.runtime(&task).await?;
    let started = Event::RunStarted {
        run_id: RUN.parse()?,
    };
    runtime.send(&now_at(1, started)?).await?;
    f.until_sequence(&task.id, 1).await?;
    Ok((task.id, runtime))
}

/// The gateway stops and its sandboxes go; `records` says whether their records stay (a host that went down) or go
/// with them (runs a failed start or an upgrade left open).
async fn sandboxes_gone(f: &Fixture, records: bool) -> TestResult {
    f.gateway.cancel();
    for handle in f.backend.list().await? {
        f.backend.lose(&handle).await?;
    }
    if !records {
        sqlx::query("DELETE FROM sandbox_instances")
            .execute(&f.pool)
            .await?;
    }
    Ok(())
}

/// The gateway stops and `id`'s sandbox alone goes; with `record` its record stays (a host that lost it), else it goes
/// too (a run a failed start left open).
async fn one_gone(f: &Fixture, id: &ConversationId, record: bool) -> TestResult {
    f.gateway.cancel();
    for handle in f.backend.list().await? {
        if &handle.conversation_id == id {
            f.backend.lose(&handle).await?;
        }
    }
    if !record {
        sqlx::query("DELETE FROM sandbox_instances WHERE conversation_id::text = $1")
            .bind(id.as_str())
            .execute(&f.pool)
            .await?;
    }
    Ok(())
}

async fn starts(f: &mut Fixture, config: &str) -> TestResult {
    f.reconfigure(config)?;
    f.restart()
        .await
        .map_err(|error| format!("the gateway didn't start: {error}").into())
}

/// Whether the gateway has recorded `id`'s new sandbox, so that its runtime may register.
async fn bound(f: &Fixture, id: &ConversationId) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sandbox_instances WHERE conversation_id::text = $1 AND phase = 'live')",
    )
    .bind(id.as_str())
    .fetch_one(&f.pool)
    .await
}

/// The next task among `waiting` that gets the one place there is.
async fn next_to_go_on(
    f: &Fixture,
    waiting: &[ConversationId],
) -> Result<ConversationId, Box<dyn std::error::Error>> {
    next_of(f, waiting, 1).await
}

/// The next task among `waiting` that gets one of `places`.
async fn next_of(
    f: &Fixture,
    waiting: &[ConversationId],
    places: usize,
) -> Result<ConversationId, Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let live = f.backend.list_conversations().await?;
            assert!(live.len() <= places, "{places} places: {live:?}");
            if let Some(id) = live.into_iter().find(|id| waiting.contains(id))
                && bound(f, &id).await?
            {
                return Ok(id);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| format!("no place for any of {waiting:?}"))?
}

/// The run goes on in `id`'s sandbox from its journal and ends, so its sandbox may give way.
async fn ends(f: &Fixture, id: &ConversationId, last: u64) -> TestResult {
    f.forget_runtime(id)?;
    let mut runtime = f.runtime_of_sandbox(id).await?;
    assert_eq!(runtime.config["last_stored_seq"], last, "{id} goes on");
    let completed = Event::RunCompleted {
        run_id: RUN.parse()?,
    };
    runtime.send(&now_at(last + 1, completed)?).await?;
    f.until_sequence(id, last + 1).await
}

/// Every run of `tasks` goes on and ends, one after another; the order they went in.
async fn all_go_on(
    f: &Fixture,
    tasks: &[ConversationId],
) -> Result<Vec<ConversationId>, Box<dyn std::error::Error>> {
    let mut waiting = tasks.to_vec();
    let mut order = Vec::new();
    while !waiting.is_empty() {
        let id = next_to_go_on(f, &waiting).await?;
        ends(f, &id, 1).await?;
        waiting.retain(|other| other != &id);
        order.push(id);
    }
    Ok(order)
}

/// The next turn `runtime` is sent.
async fn turn(
    runtime: &mut support::runtime::Runtime,
) -> Result<String, Box<dyn std::error::Error>> {
    loop {
        if let ClientFrame::UserMessage { text, .. } = runtime.action().await? {
            return Ok(text);
        }
    }
}

/// `id`'s new sandbox gets its message, and the run it starts ends.
async fn answers(f: &Fixture, id: &ConversationId) -> TestResult {
    answers_beside(f, id, 1).await
}

/// As [`answers`], where there are `places` in all.
async fn answers_beside(f: &Fixture, id: &ConversationId, places: usize) -> TestResult {
    assert_eq!(&next_of(f, std::slice::from_ref(id), places).await?, id);
    let mut runtime = f.runtime_of_sandbox(id).await?;
    assert_eq!(turn(&mut runtime).await?, "work");
    let started = Event::RunStarted {
        run_id: RUN.parse()?,
    };
    let completed = Event::RunCompleted {
        run_id: RUN.parse()?,
    };
    runtime.send(&now_at(1, started)?).await?;
    runtime.send(&now_at(2, completed)?).await?;
    f.until_sequence(id, 2).await
}

async fn message(f: &Fixture, id: &ConversationId, cookie: &str, key: &str) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    let accepted = f
        .action(&path, cookie, Some(key), &json!({"text": "work"}))
        .await?;
    assert_eq!(accepted.status(), 202);
    Ok(())
}

/// The keys of the messages `id` has waiting, oldest first.
async fn queued(f: &Fixture, id: &ConversationId) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT key FROM idempotency WHERE conversation_id::text = $1 AND execution_status = 'queued' \
         ORDER BY created_at",
    )
    .bind(id.as_str())
    .fetch_all(&f.pool)
    .await
}

/// Two tasks of one person on one workspace.
async fn on_one_workspace(
    f: &Fixture,
    cookie: &str,
) -> Result<(ConversationId, ConversationId), Box<dyn std::error::Error>> {
    let made = f
        .action(
            "/api/v1/workspaces",
            cookie,
            None,
            &json!({"name": "Shared"}),
        )
        .await?;
    let workspace: serde_json::Value = made.json().await?;
    let mut tasks = Vec::new();
    for key in ["long", "waiter"] {
        let body =
            json!({"title": "Task", "model_route": "local", "workspace_id": workspace["id"]});
        let made = f
            .action("/api/v1/conversations", cookie, Some(key), &body)
            .await?;
        let task: serde_json::Value = made.json().await?;
        tasks.push(task["id"].as_str().ok_or("task id")?.parse()?);
    }
    let waiter = tasks.pop().ok_or("waiter")?;
    Ok((tasks.pop().ok_or("long")?, waiter))
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_three_open_runs_and_one_place_the_gateway_starts_and_all_go_on(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, _) = f.admin().await?;
        let mut tasks = Vec::new();
        for _ in 0..3 {
            tasks.push(open_run(f, user.id).await?.0);
        }
        sandboxes_gone(f, false).await?;
        starts(f, ONE).await?;
        let first = next_to_go_on(f, &tasks).await?;
        // Again, while two wait: what waits is in the store, so nothing is lost with the process.
        starts(f, ONE).await?;
        assert_eq!(next_to_go_on(f, &tasks).await?, first, "it kept its place");
        assert_eq!(all_go_on(f, &tasks).await?, tasks, "the oldest run first");
        Ok(())
    })
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_more_live_sandboxes_than_places_the_gateway_starts_and_loses_none(
    pool: PgPool,
) -> TestResult {
    Box::pin(run_restarting_with(pool, None, FOUR, async |f| {
        let (user, cookie) = f.admin().await?;
        let (first, first_runtime) = open_run(f, user.id).await?;
        let (second, second_runtime) = open_run(f, user.id).await?;
        let third = f.conversation(user.id).await?.id;
        starts(f, ONE).await?;
        drop((first_runtime, second_runtime));
        let mut runtimes = Vec::new();
        for id in [&first, &second] {
            // With the sandbox's own token, as its runtime redials: the gateway still knows it.
            runtimes.push(f.runtime_for(id).await?);
        }
        message(f, &third, &cookie, "waits").await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        assert_eq!(f.backend.list().await?.len(), 2, "both are still there");
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        assert!(f.backend.created(&third).is_none(), "no place for new work");
        for (runtime, id) in runtimes.iter_mut().zip([&first, &second]) {
            let completed = Event::RunCompleted {
                run_id: RUN.parse()?,
            };
            runtime.send(&now_at(2, completed)?).await?;
            f.until_sequence(id, 2).await?;
        }
        // Both give way before the waiting work starts: the number is below the limit again.
        tokio::time::timeout(Duration::from_secs(30), async {
            while f.backend.created(&third).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .map_err(|_| "the waiting message never got a place")?;
        assert_eq!(f.backend.list_conversations().await?, [third]);
        Ok(())
    }))
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_records_without_sandboxes_are_never_made_anew_beyond_the_places(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, _) = f.admin().await?;
        let mut tasks = Vec::new();
        for _ in 0..2 {
            tasks.push(open_run(f, user.id).await?.0);
        }
        let idle = f.conversation(user.id).await?;
        drop(f.runtime(&idle).await?);
        sandboxes_gone(f, true).await?;
        starts(f, ONE).await?;
        assert_eq!(all_go_on(f, &tasks).await?, tasks);
        assert_eq!(
            f.backend.creates.load(Ordering::SeqCst),
            5,
            "three before, the two open runs' after: the idle task's sandbox wasn't needed"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_a_message_goes_after_the_three_runs_that_waited_before_it(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, cookie) = f.admin().await?;
        let (other, other_cookie) = f.member("other@example.invalid").await?;
        let mut runs = Vec::new();
        for _ in 0..3 {
            runs.push(open_run(f, user.id).await?.0);
        }
        let own = f.conversation(user.id).await?.id;
        let others = f.conversation(other.id).await?.id;
        sandboxes_gone(f, false).await?;
        starts(f, ONE).await?;
        assert_eq!(next_to_go_on(f, &runs).await?, runs[0]);
        message(f, &others, &other_cookie, "others").await?;
        message(f, &own, &cookie, "own").await?;
        // One place: the run that has it, the two that waited before the messages came, then the messages in turn.
        let mut waiting = runs.clone();
        waiting.extend([others.clone(), own.clone()]);
        for run in &runs {
            assert_eq!(&next_to_go_on(f, &waiting).await?, run);
            ends(f, run, 1).await?;
            waiting.retain(|id| id != run);
        }
        answers(f, &others).await?;
        answers(f, &own).await
    })
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_with_two_places_another_persons_message_goes_before_a_third_run(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, _) = f.admin().await?;
        let (other, other_cookie) = f.member("other@example.invalid").await?;
        let mut runs = Vec::new();
        for _ in 0..3 {
            runs.push(open_run(f, user.id).await?.0);
        }
        let others = f.conversation(other.id).await?.id;
        sandboxes_gone(f, false).await?;
        starts(f, "[sandbox]\nmax_live=2").await?;
        for run in &runs[..2] {
            assert_eq!(&next_of(f, std::slice::from_ref(run), 2).await?, run);
        }
        message(f, &others, &other_cookie, "others").await?;
        // One place is free again. The third run has waited longer, but its person has the other place.
        ends(f, &runs[0], 1).await?;
        let next = next_of(f, &[runs[2].clone(), others.clone()], 2).await?;
        assert_eq!(next, others, "who has nothing running goes first");
        ends(f, &runs[1], 1).await?;
        assert_eq!(next_of(f, &runs[2..], 2).await?, runs[2], "then the run");
        Ok(())
    })
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_a_record_that_gives_up_its_place_loses_nothing_with_it(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, cookie) = f.admin().await?;
        let (first, _first_runtime) = open_run(f, user.id).await?;
        let (second, mut runtime) = open_run(f, user.id).await?;
        let watcher = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "tail -f chat.log".into(),
        };
        runtime.send(&now_at(2, watcher)?).await?;
        f.until_sequence(&second, 2).await?;
        // Sent behind the run, so it waits for the run's end.
        message(f, &second, &cookie, "kept").await?;
        assert_eq!(queued(f, &second).await?, ["kept"]);
        sandboxes_gone(f, true).await?;
        starts(f, ONE).await?;
        assert_eq!(
            next_to_go_on(f, &[first.clone(), second.clone()]).await?,
            first
        );
        // The word about its ended watcher, beside its message (GW-I-428).
        tokio::time::timeout(Duration::from_secs(30), async {
            while queued(f, &second).await?.len() < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_, sqlx::Error>(())
        })
        .await
        .map_err(|_| "nobody told the task that its watcher ended")??;
        let waits = queued(f, &second).await?;
        assert_eq!(waits[0], "kept");
        assert!(waits[1].starts_with("watchers-ended:"), "{waits:?}");
        ends(f, &first, 1).await?;
        assert_eq!(
            next_to_go_on(f, std::slice::from_ref(&second)).await?,
            second
        );
        f.forget_runtime(&second)?;
        let mut runtime = f.runtime_of_sandbox(&second).await?;
        assert_eq!(runtime.config["last_stored_seq"], 2, "its run goes on");
        let completed = Event::RunCompleted {
            run_id: RUN.parse()?,
        };
        runtime.send(&now_at(3, completed)?).await?;
        assert_eq!(turn(&mut runtime).await?, "work", "then its message");
        Ok(())
    })
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_a_run_whose_place_was_taken_at_its_lifetime_goes_on_later(
    pool: PgPool,
) -> TestResult {
    const LIFETIME: &str = "[sandbox]\nmax_live=1\nmax_lifetime_seconds=60\nidle_seconds=86400";
    run_restarting_with(pool, None, LIFETIME, async |f| {
        let (_, cookie) = f.admin().await?;
        // Two tasks on one workspace: the waiting message then always goes before the run that comes back to the queue.
        let (long, waiter) = on_one_workspace(f, &cookie).await?;
        f.clock.freeze();
        let mut runtime = f.runtime_for(&long).await?;
        let started = Event::RunStarted {
            run_id: RUN.parse()?,
        };
        runtime.send(&now_at(1, started)?).await?;
        f.until_sequence(&long, 1).await?;
        message(f, &waiter, &cookie, "waits").await?;
        // The lifetime, then the grace a busy sandbox gets (GW-I-066).
        for step in [60, 121] {
            f.clock.observed().await?;
            f.clock.observed().await?;
            f.clock.advance(Duration::from_secs(step));
        }
        tokio::time::timeout(support::liveness(), async {
            while f.backend.destroys.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        drop(runtime);
        answers(f, &waiter).await?;
        assert_eq!(
            next_to_go_on(f, std::slice::from_ref(&long)).await?,
            long,
            "the run goes on by itself, with nobody writing"
        );
        ends(f, &long, 1).await
    })
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_a_task_deleted_while_its_run_waits_gets_no_place(pool: PgPool) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, cookie) = f.admin().await?;
        let mut tasks = Vec::new();
        for _ in 0..3 {
            tasks.push(open_run(f, user.id).await?.0);
        }
        sandboxes_gone(f, false).await?;
        starts(f, ONE).await?;
        assert_eq!(next_to_go_on(f, &tasks).await?, tasks[0]);
        let deleted = f
            .client
            .delete(f.url(&format!("/api/v1/conversations/{}", tasks[1])))
            .header("origin", f.origin())
            .header("cookie", &cookie)
            .send()
            .await?;
        assert_eq!(deleted.status(), 204);
        let left = [tasks[0].clone(), tasks[2].clone()];
        assert_eq!(all_go_on(f, &left).await?, left);
        assert_eq!(
            f.backend.creates.load(Ordering::SeqCst),
            5,
            "three before, two after: none for the deleted task"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-478
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_runs_over_their_persons_cap_go_on_later_without_a_message(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, _) = f.admin().await?;
        let mut tasks = Vec::new();
        for _ in 0..2 {
            tasks.push(open_run(f, user.id).await?.0);
        }
        sandboxes_gone(f, false).await?;
        // Places for both, so the gateway started before too; the second run then stood still until someone wrote.
        starts(f, "[sandbox]\nmax_live=4\n[admission]\nper_user=1").await?;
        assert_eq!(all_go_on(f, &tasks).await?.len(), 2);
        Ok(())
    })
    .await
}

// A sandbox that runs keeps its place first, whatever `max_live` says; a record whose sandbox is gone gets what is left.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_a_running_sandbox_keeps_its_place_before_a_gone_record(
    pool: PgPool,
) -> TestResult {
    Box::pin(run_restarting_with(pool, None, FOUR, async |f| {
        let (user, _cookie) = f.admin().await?;
        let (live, live_runtime) = open_run(f, user.id).await?;
        let (gone, _gone_runtime) = open_run(f, user.id).await?;
        one_gone(f, &gone, true).await?;
        starts(f, ONE).await?;
        drop(live_runtime);
        let mut runtime = f.runtime_for(&live).await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        assert_eq!(
            f.backend.list_conversations().await?,
            std::slice::from_ref(&live),
            "the running sandbox keeps the one place; the gone record waits"
        );
        let completed = Event::RunCompleted {
            run_id: RUN.parse()?,
        };
        runtime.send(&now_at(2, completed)?).await?;
        f.until_sequence(&live, 2).await?;
        // Its place, once given way, goes to the run that waited.
        assert_eq!(next_to_go_on(f, std::slice::from_ref(&gone)).await?, gone);
        ends(f, &gone, 1).await
    }))
    .await
}

// A run waits since it began to wait, in one order with messages: a message that waited before it goes first.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_478_a_message_that_waited_before_a_run_goes_before_it(pool: PgPool) -> TestResult {
    Box::pin(run_restarting_with(pool, None, FOUR, async |f| {
        let (user, cookie) = f.admin().await?;
        let (holder, holder_runtime) = open_run(f, user.id).await?;
        let (run, run_runtime) = open_run(f, user.id).await?;
        let asked = f.conversation(user.id).await?.id;
        // One place and two sandboxes that keep theirs: the message waits.
        starts(f, ONE).await?;
        drop((holder_runtime, run_runtime));
        let _holder = f.runtime_for(&holder).await?;
        let _run = f.runtime_for(&run).await?;
        message(f, &asked, &cookie, "asked").await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        assert!(f.backend.created(&asked).is_none(), "the message waits");
        // Then the run's sandbox and record go: it begins to wait at this start, after the message.
        one_gone(f, &run, false).await?;
        starts(f, ONE).await?;
        let mut runtime = f.runtime_for(&holder).await?;
        let completed = Event::RunCompleted {
            run_id: RUN.parse()?,
        };
        runtime.send(&now_at(2, completed)?).await?;
        f.until_sequence(&holder, 2).await?;
        assert_eq!(
            next_to_go_on(f, &[asked.clone(), run.clone()]).await?,
            asked,
            "the message waited first"
        );
        answers(f, &asked).await?;
        assert_eq!(next_to_go_on(f, std::slice::from_ref(&run)).await?, run);
        ends(f, &run, 1).await
    }))
    .await
}

/// Whether `id` has a sandbox record, in any phase: it holds a place until the record goes.
async fn recorded(f: &Fixture, id: &ConversationId) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sandbox_instances WHERE conversation_id::text = $1)",
    )
    .bind(id.as_str())
    .fetch_one(&f.pool)
    .await
}

/// An administrator stops `id`'s idle sandbox, and its record goes: it ends without an admission pass.
async fn stopped(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    let path = format!("/api/v1/admin/sandboxes/{id}/stop");
    let key = format!("stop-{id}");
    let asked = f.action(&path, cookie, Some(&key), &json!({})).await?;
    assert_eq!(asked.status(), 202);
    tokio::time::timeout(support::liveness(), async {
        while recorded(f, id).await? || f.backend.list_conversations().await?.contains(id) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| "the stopped sandbox stays")?
}

/// The next admission pass, waiting after it read the line.
async fn pass_held(f: &Fixture) -> Result<tqa_gateway::PassHold, Box<dyn std::error::Error>> {
    let hold = f.gateway.sandboxes().hold_next_pass();
    tokio::time::timeout(support::liveness(), hold.reached())
        .await
        .map_err(|_| "no admission pass came")?;
    Ok(hold)
}

// TEST: GW-I-491
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_491_a_sandbox_that_ends_while_a_pass_reads_lets_no_later_message_go_first(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, cookie) = f.admin().await?;
        let (other, other_cookie) = f.member("other@example.invalid").await?;
        let mut runs = Vec::new();
        for _ in 0..3 {
            runs.push(open_run(f, user.id).await?.0);
        }
        let others = f.conversation(other.id).await?.id;
        sandboxes_gone(f, false).await?;
        starts(f, ONE).await?;
        assert_eq!(next_to_go_on(f, &runs).await?, runs[0]);
        message(f, &others, &other_cookie, "others").await?;
        // The pass has read the line while the first run's sandbox had the one place. It ends before the pass reads on.
        let hold = pass_held(f).await?;
        ends(f, &runs[0], 1).await?;
        stopped(f, &cookie, &runs[0]).await?;
        hold.release();
        let mut waiting = vec![runs[1].clone(), runs[2].clone(), others.clone()];
        for run in &runs[1..] {
            assert_eq!(
                &next_to_go_on(f, &waiting).await?,
                run,
                "the oldest wait first"
            );
            ends(f, run, 1).await?;
            waiting.retain(|id| id != run);
        }
        answers(f, &others).await
    })
    .await
}

/// Two places, taken by two tasks of an administrator whose runs go on, and another person's message that waits: the
/// two tasks, the waiting one, and the administrator's cookie.
async fn two_busy_and_one_waiting(
    f: &mut Fixture,
) -> Result<(Vec<ConversationId>, ConversationId, String), Box<dyn std::error::Error>> {
    let (user, cookie) = f.admin().await?;
    let (other, other_cookie) = f.member("other@example.invalid").await?;
    let mut busy = Vec::new();
    for _ in 0..2 {
        busy.push(open_run(f, user.id).await?.0);
    }
    let waits = f.conversation(other.id).await?.id;
    sandboxes_gone(f, false).await?;
    starts(f, "[sandbox]\nmax_live=2").await?;
    for task in &busy {
        assert_eq!(&next_of(f, std::slice::from_ref(task), 2).await?, task);
    }
    message(f, &waits, &other_cookie, "waits").await?;
    Ok((busy, waits, cookie))
}

// TEST: GW-I-492
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_492_an_idle_sandbox_stays_when_a_place_came_free_since_the_pass_looked(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (busy, waits, cookie) = two_busy_and_one_waiting(f).await?;
        let hold = pass_held(f).await?;
        // Both go idle, and one of them ends: the place it leaves is the waiting message's.
        ends(f, &busy[0], 1).await?;
        ends(f, &busy[1], 1).await?;
        stopped(f, &cookie, &busy[0]).await?;
        let destroyed = f.backend.destroys.load(Ordering::SeqCst);
        hold.release();
        assert_eq!(next_of(f, std::slice::from_ref(&waits), 2).await?, waits);
        // A sandbox asked to go would be gone by the time the message has its answer.
        answers_beside(f, &waits, 2).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), destroyed);
        assert!(bound(f, &busy[1]).await?, "the idle sandbox stays");
        Ok(())
    })
    .await
}

// TEST: GW-I-492
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_492_an_idle_sandbox_still_gives_way_when_no_place_came_free(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (busy, waits, _) = two_busy_and_one_waiting(f).await?;
        let hold = pass_held(f).await?;
        ends(f, &busy[1], 1).await?;
        hold.release();
        answers_beside(f, &waits, 2).await?;
        assert!(!bound(f, &busy[1]).await?, "the idle sandbox gave way");
        assert!(bound(f, &busy[0]).await?, "the busy one never does");
        Ok(())
    })
    .await
}

// TEST: GW-I-479
/// What an administrator reads on Settings › Sandboxes as waiting: every task that waits, with a message or a run.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_479_the_administrators_count_of_waiting_tasks_has_the_waiting_runs(
    pool: PgPool,
) -> TestResult {
    run_restarting_with(pool, None, FOUR, async |f| {
        let (user, cookie) = f.admin().await?;
        let mut runs = Vec::new();
        for _ in 0..3 {
            runs.push(open_run(f, user.id).await?.0);
        }
        let writes = f.conversation(user.id).await?.id;
        sandboxes_gone(f, false).await?;
        starts(f, ONE).await?;
        assert_eq!(next_to_go_on(f, &runs).await?, runs[0]);
        message(f, &writes, &cookie, "waits").await?;
        // A run with a message of its own is one task that waits, not two.
        message(f, &runs[1], &cookie, "behind").await?;
        let answer = f.get("/api/v1/admin/sandboxes", &cookie).await?;
        assert_eq!(answer.status(), 200);
        let page: serde_json::Value = answer.json().await?;
        let waiting = page.pointer("/totals/waiting").ok_or("no count")?;
        assert_eq!(waiting, &json!(3), "two runs and a message: {page}");
        Ok(())
    })
    .await
}
