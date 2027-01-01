//! GW-I-606 (ADR-0042, amended 25 Dec 2026): a task whose watcher runs keeps its workspace. Another task of the same
//! workspace waits until the watcher has ended, however long, as nothing but a stop ends a watcher (GW-I-605); before, a
//! message to the other task ended the watcher's sandbox at once, and told nobody. What still ends such a sandbox past
//! its lifetime: the watcher's stop, a delete, an administrator, another environment, a person switched off.
//! GW-I-830, GW-I-831: after an administrator's stop or another environment the task can go on, so it is told once, as
//! after a lost sandbox, and starts its watchers again in the new one. A deleted task and a person switched off aren't.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId, Event, QueueReason, SandboxState, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for several admission passes and passes of the sandbox's worker.
const QUIET: Duration = Duration::from_secs(2);
/// A one-minute lifetime and a one-day idle window, so only the lifetime acts.
const LIFETIME: &str = "[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
/// As [`LIFETIME`], with a second environment to change to.
const TWO_ENVIRONMENTS: &str = "[[templates]]\nname='workstation'\ndisplay_name='Workstation'\nimage='sha256:1111111111111111111111111111111111111111111111111111111111111111'\ncapabilities=['shell']\ndefault=true\n[[templates]]\nname='minimal'\ndisplay_name='Minimal'\nimage='sha256:2222222222222222222222222222222222222222222222222222222222222222'\ncapabilities=['shell']\n[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
/// Two places for one person: a third task waits for one of them.
const TWO: &str = "[sandbox]\nidle_seconds=3600\nmax_live=6\n[admission]\nslots=2\nper_user=2";

fn at(seq: u64, ts: &str, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: ts.into(),
        event,
    }
}

fn now_at(seq: u64, event: Event) -> Result<ServerFrame> {
    let now =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    Ok(at(seq, &now, event))
}

fn watcher() -> Event {
    Event::WatcherStarted {
        watcher: "w1".into(),
        command: "tail -f chat.log".into(),
    }
}

fn stopped() -> Event {
    Event::WatcherEnded {
        watcher: "w1".into(),
        reason: tqa_types::WatcherEndReason::StoppedByPerson,
        status: None,
    }
}

async fn message(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    let sent = f
        .action(
            &path,
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &json!({"text": text}),
        )
        .await?;
    assert_eq!(sent.status(), 202, "{text}");
    Ok(())
}

/// Waits for `condition`, asked again every few milliseconds.
async fn until(what: &str, condition: impl AsyncFn() -> Result<bool>) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while !condition().await? {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| format!("never: {what}"))?
}

fn destroyed(f: &Fixture) -> usize {
    f.backend.destroys.load(Ordering::SeqCst)
}

async fn has_sandbox(f: &Fixture, id: &ConversationId) -> Result<bool> {
    Ok(f.backend.list_conversations().await?.contains(id))
}

/// The turns a sandbox's end made for the task.
async fn told(f: &Fixture, id: &ConversationId) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watchers-ended:%'",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

/// The next message its runtime is given.
async fn given(runtime: &mut Runtime) -> Result<String> {
    loop {
        if let ClientFrame::UserMessage { text, .. } = runtime.action().await? {
            return Ok(text);
        }
    }
}

/// Two tasks on one workspace. The first has a sandbox whose run ended; its lease has run out, as it has 90 s after any
/// run: only a run sends heartbeats.
struct Shared {
    workspace: String,
    first: ConversationId,
    second: ConversationId,
    runtime: Runtime,
    cookie: String,
}

async fn shared(f: &Fixture) -> Result<Shared> {
    let (_, cookie) = f.admin().await?;
    let (status, created) = support::call(
        f,
        Method::POST,
        "/api/v1/workspaces",
        &cookie,
        (Some(json!({"name": "Shared"})), None),
    )
    .await?;
    assert_eq!(status, 201, "{created}");
    let workspace = created["id"].as_str().ok_or("workspace id")?.to_owned();
    let mut tasks = Vec::new();
    for (key, title) in [("watching", "Watches the chat"), ("waiting", "Waits")] {
        let body = json!({"title": title, "model_route": "local", "workspace_id": workspace});
        let (status, task) = support::call(
            f,
            Method::POST,
            "/api/v1/conversations",
            &cookie,
            (Some(body), Some(key)),
        )
        .await?;
        assert_eq!(status, 201, "{task}");
        tasks.push(task["id"].as_str().ok_or("id")?.parse::<ConversationId>()?);
    }
    let second = tasks.pop().ok_or("second")?;
    let first = tasks.pop().ok_or("first")?;
    let mut runtime = f.runtime_for(&first).await?;
    let run_id: tqa_types::RunId = "r-1".parse()?;
    let started = Event::RunStarted {
        run_id: run_id.clone(),
    };
    runtime.send(&now_at(1, started)?).await?;
    runtime
        .send(&now_at(2, Event::RunCompleted { run_id })?)
        .await?;
    f.until_sequence(&first, 2).await?;
    lease_ran_out(f, &workspace).await?;
    Ok(Shared {
        workspace,
        first,
        second,
        runtime,
        cookie,
    })
}

async fn lease_ran_out(f: &Fixture, workspace: &str) -> TestResult {
    sqlx::query(
        "UPDATE workspaces SET lease_expires_at=CURRENT_TIMESTAMP-interval '1 second' WHERE id=$1",
    )
    .bind(Uuid::parse_str(workspace)?)
    .execute(&f.pool)
    .await?;
    Ok(())
}

/// The first task's watcher starts.
async fn watches(f: &Fixture, s: &mut Shared) -> TestResult {
    s.runtime.send(&now_at(3, watcher())?).await?;
    f.until_sequence(&s.first, 3).await
}

/// Who holds the workspace, as its page has it.
async fn lease(f: &Fixture, s: &Shared) -> Result<Value> {
    let path = format!("/api/v1/workspaces/{}", s.workspace);
    let (status, body) = support::call(f, Method::GET, &path, &s.cookie, (None, None)).await?;
    assert_eq!(status, 200, "{body}");
    Ok(body["lease"].clone())
}

// TEST: GW-I-606
/// The other task waits, and its page can say for whom; when the watcher ended, the workspace goes over as before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_a_watching_task_keeps_its_workspace(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut s = shared(f).await?;
        assert_ne!(lease(f, &s).await?["watching"], true);
        watches(f, &mut s).await?;
        message(f, &s.cookie, &s.second, "two").await?;
        tokio::time::sleep(QUIET).await;
        assert_eq!(destroyed(f), 0, "ended under its watcher");
        assert!(!has_sandbox(f, &s.second).await?);
        let waiting = f.stream(&s.second, &s.cookie, 0).await?;
        assert_eq!(
            (waiting.initial, waiting.initial_reason),
            (SandboxState::Queued, Some(QueueReason::Workspace))
        );
        let held = lease(f, &s).await?;
        assert_eq!(held["watching"], true, "{held}");
        assert_eq!(held["title"], "Watches the chat", "{held}");

        s.runtime.send(&now_at(4, stopped())?).await?;
        until("the workspace goes to the task that waits", async || {
            has_sandbox(f, &s.second).await
        })
        .await?;
        assert_eq!(destroyed(f), 1);
        assert_eq!(
            told(f, &s.first).await?,
            0,
            "told of a watcher that had ended"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-606
/// What the watcher wakes its task for still goes to it, though the other task's message is older: it used to wait for
/// that one's turn, which now doesn't come while the watcher runs.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_a_watching_task_takes_its_turns_before_an_older_waiter(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let mut s = shared(f).await?;
        watches(f, &mut s).await?;
        message(f, &s.cookie, &s.second, "two").await?;
        tokio::time::sleep(QUIET).await;
        message(f, &s.cookie, &s.first, "for the watching task").await?;
        let text = tokio::time::timeout(support::liveness(), given(&mut s.runtime))
            .await
            .map_err(|_| "its turn waits behind a task that waits for it")??;
        assert_eq!(text, "for the watching task");
        assert_eq!(destroyed(f), 0);
        Ok(())
    })
    .await
}

// TEST: GW-I-606
/// The watcher starts just after the pass that chose to hand the workspace over: asked again, the sandbox stays.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_a_watcher_that_starts_as_the_workspace_goes_keeps_it(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut s = shared(f).await?;
        let hold = f.gateway.sandboxes().hold_next_ask();
        message(f, &s.cookie, &s.second, "two").await?;
        tokio::time::timeout(support::liveness(), hold.reached())
            .await
            .map_err(|_| "nobody asked for the workspace")?;
        watches(f, &mut s).await?;
        hold.release();
        tokio::time::sleep(QUIET).await;
        assert_eq!(destroyed(f), 0, "ended under its watcher");
        assert!(has_sandbox(f, &s.first).await?);
        Ok(())
    })
    .await
}

// TEST: GW-I-606
/// A watcher whose start is journaled only once the sandbox is marked to go can't keep it any more. Its task is told, as
/// after any end that isn't its person's, and gets its turn after the task that waited.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_a_watcher_too_late_to_keep_it_wakes_its_task(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let s = shared(f).await?;
        for statement in [
            "CREATE FUNCTION late_watcher() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             INSERT INTO events (conversation_id, seq, ts, frame) VALUES (NEW.conversation_id, 3, CURRENT_TIMESTAMP, \
             json_build_object('type', 'event', 'seq', 3, 'ts', to_char(CURRENT_TIMESTAMP AT TIME ZONE 'UTC', \
             'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'), 'event', json_build_object('type', 'watcher.started', 'watcher', 'w1', \
             'command', 'tail -f chat.log'))::jsonb); RETURN NEW; END $$",
            "CREATE TRIGGER late_watcher AFTER UPDATE ON sandbox_instances FOR EACH ROW \
             WHEN (OLD.phase <> 'destroying' AND NEW.phase = 'destroying') EXECUTE FUNCTION late_watcher()",
        ] {
            sqlx::query(statement).execute(&f.pool).await?;
        }
        message(f, &s.cookie, &s.second, "two").await?;
        until("the workspace goes to the task that waits", async || {
            has_sandbox(f, &s.second).await
        })
        .await?;
        until("its task is told", async || Ok(told(f, &s.first).await? == 1)).await?;
        assert_eq!(destroyed(f), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-606
/// The same for a sandbox chosen to make room for a task elsewhere: another one goes in its stead.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_a_watcher_that_starts_as_its_place_goes_keeps_it(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, TWO, async |f| {
        let mut s = shared(f).await?;
        let owner = f.admin_once().await?.0.id;
        let other = f.conversation(owner).await?;
        let mut idle = f.runtime(&other).await?;
        let run_id: tqa_types::RunId = "r-2".parse()?;
        let started = Event::RunStarted {
            run_id: run_id.clone(),
        };
        idle.send(&now_at(1, started)?).await?;
        idle.send(&now_at(2, Event::RunCompleted { run_id })?)
            .await?;
        f.until_sequence(&other.id, 2).await?;
        let hold = f.gateway.sandboxes().hold_next_ask();
        let waiter = f.conversation(owner).await?.id;
        message(f, &s.cookie, &waiter, "waits").await?;
        tokio::time::timeout(support::liveness(), hold.reached())
            .await
            .map_err(|_| "nothing was chosen to make room")?;
        watches(f, &mut s).await?;
        hold.release();
        until("the task that waits gets a place", async || {
            has_sandbox(f, &waiter).await
        })
        .await?;
        assert!(has_sandbox(f, &s.first).await?, "ended under its watcher");
        assert!(!has_sandbox(f, &other.id).await?, "the idle one made room");
        Ok(())
    })
    .await
}

// TEST: GW-I-606
/// A watcher of an earlier sandbox keeps nothing: neither the workspace nor, past the lifetime, the sandbox.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_an_earlier_sandbox_s_watcher_keeps_nothing(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, LIFETIME, async |f| {
        f.clock.freeze();
        let mut s = shared(f).await?;
        // Its start is in the journal, never its end; it is from long before this sandbox.
        s.runtime
            .send(&at(3, "2026-01-01T00:00:00Z", watcher()))
            .await?;
        f.until_sequence(&s.first, 3).await?;
        assert_ne!(lease(f, &s).await?["watching"], true);
        message(f, &s.cookie, &s.second, "two").await?;
        until("the workspace goes to the task that waits", async || {
            has_sandbox(f, &s.second).await
        })
        .await?;
        assert_eq!(destroyed(f), 1);

        let owner = f.admin_once().await?.0.id;
        let alone = f.conversation(owner).await?;
        let mut runtime = f.runtime(&alone).await?;
        runtime
            .send(&at(1, "2026-01-01T00:00:00Z", watcher()))
            .await?;
        f.until_sequence(&alone.id, 1).await?;
        f.clock.observed().await?;
        f.clock.advance(Duration::from_secs(61));
        until("past its lifetime it goes", async || {
            Ok(!has_sandbox(f, &alone.id).await?)
        })
        .await
    })
    .await
}

/// A way in which a person or an administrator ends a watching sandbox.
#[derive(Clone, Copy, Debug)]
enum End {
    Delete,
    Administrator,
    Environment,
    SwitchedOff,
}

async fn ends(
    f: &Fixture,
    (admin, cookie): (&str, &str),
    owner: Uuid,
    task: &str,
    end: End,
) -> TestResult {
    let (method, path, who, body) = match end {
        End::Delete => (
            Method::DELETE,
            format!("/api/v1/conversations/{task}"),
            cookie,
            None,
        ),
        End::Administrator => (
            Method::POST,
            format!("/api/v1/admin/sandboxes/{task}/stop"),
            admin,
            Some(json!({})),
        ),
        End::Environment => (
            Method::PUT,
            format!("/api/v1/conversations/{task}/environment"),
            cookie,
            Some(json!({"template": "minimal"})),
        ),
        End::SwitchedOff => (
            Method::PATCH,
            format!("/api/v1/users/{owner}"),
            admin,
            Some(json!({"disabled": true})),
        ),
    };
    let (status, answer) = support::call(f, method, &path, who, (body, Some("ends"))).await?;
    assert!((200..300).contains(&status), "{end:?}: {status} {answer}");
    Ok(())
}

/// A member's sandbox nine lifetimes old, its watcher running, ended by `end`: it goes, and its task is told once with
/// `why` when it can go on, else nothing.
async fn ended_past_its_lifetime(pool: PgPool, end: End, why: Option<&str>) -> TestResult {
    support::run_configured(pool, None, TWO_ENVIRONMENTS, async |f| {
        let (_, admin) = f.admin().await?;
        let (person, cookie) = f.member("watches@example.invalid").await?;
        let task = f.conversation(person.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&now_at(1, watcher())?).await?;
        f.until_sequence(&task.id, 1).await?;
        f.clock.observed().await?;
        f.clock.advance(Duration::from_mins(9));
        tokio::time::sleep(QUIET).await;
        assert_eq!(destroyed(f), 0, "ended under its watcher");
        ends(f, (&admin, &cookie), person.id, task.id.as_str(), end).await?;
        until("its sandbox goes", async || {
            Ok(!has_sandbox(f, &task.id).await?)
        })
        .await?;
        let Some(why) = why else {
            tokio::time::sleep(QUIET).await;
            assert_eq!(told(f, &task.id).await?, 0, "{end:?}");
            return Ok(());
        };
        until("its task is told", async || {
            Ok(told(f, &task.id).await? == 1)
        })
        .await?;
        until("a new sandbox starts for it", async || {
            has_sandbox(f, &task.id).await
        })
        .await?;
        let mut next = f.runtime_of_sandbox(&task.id).await?;
        let text = tokio::time::timeout(support::liveness(), given(&mut next)).await??;
        assert!(text.starts_with("Your watcher w1 ended: "), "{text}");
        for said in [
            why,
            "w1 ran `tail -f chat.log`",
            "start it again with tqa-watch",
        ] {
            assert!(text.contains(said), "{said} in {text}");
        }
        // The new one has no watcher yet: nothing more is told, however long it lives.
        tokio::time::sleep(QUIET).await;
        assert_eq!(told(f, &task.id).await?, 1, "{end:?}: told once");
        Ok(())
    })
    .await
}

// TEST: GW-I-606
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_a_delete_ends_it(pool: PgPool) -> TestResult {
    ended_past_its_lifetime(pool, End::Delete, None).await
}

// TEST: GW-I-830
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_830_an_administrator_s_stop_wakes_the_task_to_start_it_again(
    pool: PgPool,
) -> TestResult {
    let why = Some("was stopped by an administrator");
    ended_past_its_lifetime(pool, End::Administrator, why).await
}

// TEST: GW-I-831
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_831_another_environment_wakes_the_task_to_start_it_again(pool: PgPool) -> TestResult {
    let why = Some("ended as the task's environment was changed");
    ended_past_its_lifetime(pool, End::Environment, why).await
}

// TEST: GW-I-606
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_606_switching_its_person_off_ends_it(pool: PgPool) -> TestResult {
    ended_past_its_lifetime(pool, End::SwitchedOff, None).await
}

// TEST: GW-I-832
/// Told once and never in a loop: where the environment can't start after an administrator's stop, its task has the one
/// turn, and no other comes of it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_832_an_environment_that_can_t_start_is_told_once(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, TWO_ENVIRONMENTS, async |f| {
        let (_, admin) = f.admin().await?;
        let (person, cookie) = f.member("watches@example.invalid").await?;
        let task = f.conversation(person.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&now_at(1, watcher())?).await?;
        f.until_sequence(&task.id, 1).await?;
        f.backend.fail_create.store(true, Ordering::SeqCst);
        let who = (admin.as_str(), cookie.as_str());
        ends(f, who, person.id, task.id.as_str(), End::Administrator).await?;
        until("its task is told", async || {
            Ok(told(f, &task.id).await? == 1)
        })
        .await?;
        tokio::time::sleep(QUIET * 2).await;
        assert_eq!(told(f, &task.id).await?, 1, "told once");
        assert!(!has_sandbox(f, &task.id).await?);
        Ok(())
    })
    .await
}

// TEST: GW-I-834
/// The hour's wakes used up, an administrator's stop still wakes the task: a person ended that sandbox by hand, so no loop
/// comes of it, and dropped like a report, it left the task without its watcher for good.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_834_a_person_s_end_is_told_past_the_hour_s_wakes(pool: PgPool) -> TestResult {
    stopped_by_hand_after(pool, 2, false).await
}

// TEST: GW-I-835
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_835_a_person_s_end_that_reaches_the_limit_says_both(pool: PgPool) -> TestResult {
    stopped_by_hand_after(pool, 1, true).await
}

/// One wake an hour: a watcher wakes its task `wakes` times, each turn runs its course, and an administrator stops the
/// sandbox. The task is told of the end, and with it of the limit if that word is the one that reaches it.
async fn stopped_by_hand_after(pool: PgPool, wakes: u32, says_limit: bool) -> TestResult {
    let config = format!("{TWO_ENVIRONMENTS}\n[tasks]\nwatcher_wakes_per_hour=1");
    support::run_configured(pool, None, &config, async |f| {
        let (_, admin) = f.admin().await?;
        let (person, cookie) = f.member("watches@example.invalid").await?;
        let task = f.conversation(person.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runtime.send(&now_at(1, watcher())?).await?;
        // A run in progress keeps every turn waiting, so that they can be counted.
        runtime.send(&now_at(2, ran("r-1")?)?).await?;
        for seq in 3..3 + u64::from(wakes) {
            let woke = Event::WatcherWoke {
                watcher: "w1".into(),
                lines: vec!["news".into()],
                left_out: 0,
                exit: None,
            };
            runtime.send_live(&now_at(seq, woke)?).await?;
        }
        until("the wakes wait, the second as the word of the limit", async || {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM idempotency WHERE conversation_id=$1 AND key LIKE 'watcher-wake:%'",
            )
            .bind(Uuid::parse_str(task.id.as_str())?)
            .fetch_one(&f.pool)
            .await?;
            Ok(waiting == i64::from(wakes))
        })
        .await?;
        let ran_out = 3 + u64::from(wakes);
        runtime.send(&now_at(ran_out, done("r-1")?)?).await?;
        // Nobody can stop a sandbox with messages waiting: each turn runs its course first.
        let mut seq = ran_out;
        while let Some(frame) = runtime.try_action(QUIET).await? {
            if let ClientFrame::UserMessage { .. } = frame {
                let run = format!("r-{}", seq + 1);
                runtime.send(&now_at(seq + 1, ran(&run)?)?).await?;
                runtime.send(&now_at(seq + 2, done(&run)?)?).await?;
                seq += 2;
            }
        }
        assert!(seq > ran_out, "no turn came");
        f.until_sequence(&task.id, seq).await?;
        let who = (admin.as_str(), cookie.as_str());
        ends(f, who, person.id, task.id.as_str(), End::Administrator).await?;
        until("its task is told", async || {
            Ok(told(f, &task.id).await? == 1)
        })
        .await?;
        let frame: Vec<u8> = sqlx::query_scalar(
            "SELECT queued_frame FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watchers-ended:%'",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        let ClientFrame::UserMessage { text, .. } = ClientFrame::parse(&frame)? else {
            return Err("not a turn".into());
        };
        assert!(
            text.starts_with("Your watcher w1 ended: its sandbox was stopped by an administrator"),
            "{text}"
        );
        assert_eq!(text.contains("in the last hour"), says_limit, "{text}");
        Ok(())
    })
    .await
}

fn ran(run: &str) -> Result<Event> {
    Ok(Event::RunStarted {
        run_id: run.parse()?,
    })
}

fn done(run: &str) -> Result<Event> {
    Ok(Event::RunCompleted {
        run_id: run.parse()?,
    })
}
