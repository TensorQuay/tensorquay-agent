//! GW-I-503 (ADR-0016's amendment of 19 Dec 2026, point 7): a Desktop its person takes over just as the gateway closes
//! it is never closed under them, whatever the gateway closes it for, and one already stopping is never taken over.
//! The moment is made certain, not timed: the worker has decided and waits for the task's row (`support/closing.rs`),
//! or the sandbox's removal is held in the engine.
#[path = "support/closing.rs"]
mod closing;
#[path = "support/held_desktop.rs"]
mod held_desktop;
#[path = "support/fixture.rs"]
mod support;

use std::{sync::atomic::Ordering, time::Duration};

use closing::while_closing;
use futures::{SinkExt, StreamExt};
use held_desktop::{Socket, bridge, desktop, taken_over, until_holder, viewer};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, liveness, runtime::Runtime};
use tokio_tungstenite::tungstenite::Message;
use tqa_types::{ConversationId, Event, ServerFrame};
use uuid::Uuid;

/// Keeps the task's row and changes nothing in it.
const ROW: &str = "UPDATE conversations SET title=title WHERE id=$1 AND $2";
const LIFETIME: Duration = Duration::from_hours(8);
const IDLE: Duration = Duration::from_mins(10);

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A person's Desktop, live, its page open beside it, and another task of theirs in the same workspace.
struct Desk {
    workspace: String,
    task: ConversationId,
    other: ConversationId,
    runtime: Runtime,
    page: Socket,
    _bridge: Socket,
    cookie: String,
}

async fn event(
    f: &Fixture,
    desk: (&mut Runtime, &ConversationId),
    seq: u64,
    event: Event,
) -> TestResult {
    desk.0
        .send(&ServerFrame::Event {
            seq: seq.into(),
            run_id: Some("r-1".parse()?),
            step: None,
            ts: "2026-12-22T12:00:00Z".into(),
            event,
        })
        .await?;
    f.until_sequence(desk.1, seq).await
}

impl Desk {
    /// Its run started, and ended with a clean reset when `ended`: idle, it may give way.
    async fn open(f: &Fixture, ended: bool) -> Result<Self> {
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
        for key in ["desktop-task", "other-task"] {
            let body = json!({"title": "Task", "model_route": "local", "workspace_id": workspace});
            let (status, task) = support::call(
                f,
                Method::POST,
                "/api/v1/conversations",
                &cookie,
                (Some(body), Some(key)),
            )
            .await?;
            assert_eq!(status, 201, "{task}");
            tasks.push(
                task["id"]
                    .as_str()
                    .ok_or("task id")?
                    .parse::<ConversationId>()?,
            );
        }
        let other = tasks.pop().ok_or("other")?;
        let task = tasks.pop().ok_or("task")?;
        desktop(f, &task).await?;
        let mut runtime = f.runtime_for(&task).await?;
        let run_id: tqa_types::RunId = "r-1".parse()?;
        let started = Event::RunStarted {
            run_id: run_id.clone(),
        };
        event(f, (&mut runtime, &task), 1, started).await?;
        if ended {
            event(f, (&mut runtime, &task), 2, Event::RunCompleted { run_id }).await?;
            reset(&mut runtime).await?;
        }
        let mut page = viewer(f, &task, &cookie).await?;
        let bridge = bridge(f, &task).await?;
        until_holder(&mut page, "none").await?;
        Ok(Self {
            workspace,
            task,
            other,
            runtime,
            page,
            _bridge: bridge,
            cookie,
        })
    }

    async fn asks(&mut self, what: &str) -> TestResult {
        self.page
            .send(Message::Text(json!({"type": what}).to_string().into()))
            .await?;
        Ok(())
    }

    /// Asks for the Take over, and returns once the gateway holds the screen for this page.
    async fn takes_over(&mut self, f: &Fixture) -> TestResult {
        self.asks("take_over").await?;
        tokio::time::timeout(liveness(), async {
            while !screen_held(f, &self.cookie, &self.task).await? {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok(())
        })
        .await
        .map_err(|_| "the screen was never held")?
    }

    /// The person still has it all: their sandbox, their control, and no notice that it ended.
    async fn is_theirs(&mut self, f: &Fixture, phase: Option<String>) -> TestResult {
        assert_eq!(phase.as_deref(), Some("live"), "closed under its person");
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        until_holder(&mut self.page, "you").await?;
        assert_eq!(notices(f, &self.task).await?, ["screen.taken_over"]);
        Ok(())
    }
}

async fn reset(runtime: &mut Runtime) -> TestResult {
    runtime
        .send(&ServerFrame::ScreenReset {
            ok: true,
            ready: true,
            kept: false,
        })
        .await?;
    Ok(())
}

async fn screen_held(f: &Fixture, cookie: &str, task: &ConversationId) -> Result<bool> {
    let (status, body) = support::call(
        f,
        Method::GET,
        "/api/v1/admin/sandboxes",
        cookie,
        (None, None),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    Ok(body["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .any(|row| row["conversation_id"] == task.as_str() && row["screen_held"] == true))
}

async fn notices(f: &Fixture, task: &ConversationId) -> Result<Vec<String>> {
    Ok(
        sqlx::query_scalar("SELECT kind FROM screen_notices WHERE conversation_id=$1 ORDER BY id")
            .bind(Uuid::parse_str(task.as_str())?)
            .fetch_all(&f.pool)
            .await?,
    )
}

async fn message(f: &Fixture, task: &ConversationId, cookie: &str) -> TestResult {
    let accepted = f
        .action(
            &format!("/api/v1/conversations/{task}/messages"),
            cookie,
            Some("waiting"),
            &json!({"text": "work"}),
        )
        .await?;
    assert_eq!(accepted.status(), 202);
    Ok(())
}

/// Waits for `step`, a frozen clock moving on meanwhile.
async fn until(f: &Fixture, step: &str, done: impl Fn() -> bool) -> TestResult {
    tokio::time::timeout(liveness(), async {
        for look in 1.. {
            if done() {
                return;
            }
            if look % 40 == 0 {
                f.clock.moves_on();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| format!("never happened: {step}"))?;
    Ok(())
}

/// By the clock alone: `past` moves it once the worker has seen the task as it is.
async fn by_the_clock(f: &Fixture, ended: bool, past: Duration) -> Result<Desk> {
    let mut desk = Desk::open(f, ended).await?;
    f.clock.freeze();
    // Several passes of the worker, each of which reads the clock a few times: it has seen the run's end by then.
    for _ in 0..12 {
        f.clock.observed().await?;
    }
    let task = desk.task.clone();
    // Never before its time: a minute short of its idle time it is all there.
    let mut left = past;
    if past == IDLE {
        left = Duration::from_mins(1);
        f.clock.advance(past.saturating_sub(left));
        for _ in 0..3 {
            f.clock.observed().await?;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0, "too early");
    }
    let phase = while_closing(
        f,
        &task,
        ROW,
        async || {
            f.clock.advance(left);
            Ok(())
        },
        async || desk.takes_over(f).await,
    )
    .await?;
    if !ended {
        assert_eq!(phase.as_deref(), Some("live"), "closed under its person");
        // The Take over stops the run, and control waits for that run's end and its reset.
        let run_id = "r-1".parse()?;
        event(
            f,
            (&mut desk.runtime, &task),
            2,
            Event::RunCancelled {
                run_id,
                cause: None,
            },
        )
        .await?;
        reset(&mut desk.runtime).await?;
    }
    desk.is_theirs(f, phase).await?;
    Ok(desk)
}

// TEST: GW-I-503
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_taken_over_as_its_idle_time_ends_stays(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut desk = by_the_clock(f, true, IDLE).await?;
        desk.asks("hand_back").await?;
        until_holder(&mut desk.page, "none").await?;
        let gone = || f.backend.destroys.load(Ordering::SeqCst) == 1;
        until(f, "handed back and idle, it goes", gone).await
    })
    .await
}

// TEST: GW-I-503
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_taken_over_as_its_lifetime_ends_stays(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut desk = by_the_clock(f, true, LIFETIME).await?;
        desk.asks("hand_back").await?;
        let gone = || f.backend.destroys.load(Ordering::SeqCst) == 1;
        until(f, "handed back past its lifetime, it goes", gone).await
    })
    .await
}

// TEST: GW-I-503
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_working_desktop_taken_over_as_its_lifetime_ends_stays(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        by_the_clock(f, false, LIFETIME * 2).await?;
        Ok(())
    })
    .await
}

/// Another task waits for what the Desktop has; the Desktop is asked to give way and taken over before it does.
async fn asked_to_give_way(
    f: &Fixture,
    lapsed: bool,
    waiting: impl AsyncFnOnce(&Desk) -> Result<(ConversationId, String)>,
) -> TestResult {
    let mut desk = Desk::open(f, true).await?;
    if lapsed {
        sqlx::query("UPDATE workspaces SET lease_expires_at=CURRENT_TIMESTAMP-interval '1 second' WHERE id=$1")
            .bind(Uuid::parse_str(&desk.workspace)?)
            .execute(&f.pool)
            .await?;
    }
    let (waiting, its_cookie) = waiting(&desk).await?;
    let task = desk.task.clone();
    let phase = while_closing(
        f,
        &task,
        ROW,
        async || message(f, &waiting, &its_cookie).await,
        async || desk.takes_over(f).await,
    )
    .await?;
    desk.is_theirs(f, phase).await?;
    for _ in 0..3 {
        f.gateway.sandboxes().admission_pass_now().await?;
    }
    assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
    assert!(
        f.backend.created(&waiting).is_none(),
        "the other task waits"
    );
    desk.asks("hand_back").await?;
    until_holder(&mut desk.page, "none").await?;
    // A sign-in may be in it since: a run's end releases it (GW-U-200).
    reset(&mut desk.runtime).await?;
    tokio::time::timeout(liveness(), async {
        while f.backend.created(&waiting).is_none() {
            f.gateway.sandboxes().admission_pass_now().await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| "handed back, it never gave way")?
}

// TEST: GW-I-503
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_taken_over_as_it_hands_its_workspace_over_stays(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        asked_to_give_way(f, false, async |desk| {
            Ok((desk.other.clone(), desk.cookie.clone()))
        })
        .await
    })
    .await
}

// TEST: GW-I-503
/// A Desktop with no run sends no heartbeats, so its lease runs out soon: held, it isn't dead (GW-I-499).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_taken_over_with_its_lease_run_out_stays(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        asked_to_give_way(f, true, async |desk| {
            Ok((desk.other.clone(), desk.cookie.clone()))
        })
        .await
    })
    .await
}

// TEST: GW-I-503
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_taken_over_as_it_is_evicted_stays(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "[admission]\nslots=1\nper_user=1", async |f| {
        asked_to_give_way(f, false, async |_| {
            // Another person's task, so it waits for the slot, not for its owner's cap.
            let (other, cookie) = f.member("slot-waiter@example.invalid").await?;
            Ok((f.conversation(other.id).await?.id, cookie))
        })
        .await
    })
    .await
}

// TEST: GW-I-503
/// A closing that came to nothing, here for a pin set meanwhile, leaves a Desktop that can be taken over.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_whose_closing_came_to_nothing_can_be_taken_over(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let mut desk = Desk::open(f, true).await?;
        f.clock.freeze();
        f.clock.observed().await?;
        f.clock.observed().await?;
        let phase = while_closing(
            f,
            &desk.task,
            "UPDATE conversations SET pinned=$2 WHERE id=$1",
            async || {
                f.clock.advance(Duration::from_mins(10));
                Ok(())
            },
            async || Ok(()),
        )
        .await?;
        desk.asks("take_over").await?;
        desk.is_theirs(f, phase).await
    })
    .await
}

/// `stop` begins the closing of an idle Desktop: until it is gone nobody takes it over, and the task's next one is as
/// any other.
async fn stopping(f: &Fixture, stop: impl AsyncFnOnce(&Desk) -> TestResult) -> TestResult {
    let mut desk = Desk::open(f, true).await?;
    f.backend.hold_destroy.store(true, Ordering::SeqCst);
    stop(&desk).await?;
    let removing = || f.backend.destroys.load(Ordering::SeqCst) == 1;
    until(f, "its removal began", removing).await?;
    desk.asks("take_over").await?;
    assert_eq!(
        refused(&mut desk.page).await?,
        (4409, "sandbox_stopping".to_owned())
    );
    assert!(!screen_held(f, &desk.cookie, &desk.task).await?);
    let said = notices(f, &desk.task).await?;
    assert!(
        !said
            .iter()
            .any(|kind| kind.starts_with("screen.taken_over")),
        "{said:?}"
    );
    f.backend.hold_destroy.store(false, Ordering::SeqCst);
    f.backend.release_destroy.notify_waiters();
    // The task's next sandbox can be taken over.
    let task = desk.task.clone();
    tokio::time::timeout(liveness(), async {
        while sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM sandbox_instances WHERE conversation_id=$1)",
        )
        .bind(Uuid::parse_str(task.as_str())?)
        .fetch_one(&f.pool)
        .await?
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| "the stopped sandbox never went")??;
    f.forget_runtime(&task)?;
    let _next = f.runtime_for(&task).await?;
    let _held = taken_over(f, &task, &desk.cookie).await?;
    Ok(())
}

// TEST: GW-I-503
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_an_administrator_stops_is_not_taken_over(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        stopping(f, async |desk| {
            let stop = format!("/api/v1/admin/sandboxes/{}/stop", desk.task);
            let (status, body) =
                support::call(f, Method::POST, &stop, &desk.cookie, (None, Some("stop"))).await?;
            assert_eq!(status, 202, "{body}");
            Ok(())
        })
        .await
    })
    .await
}

// TEST: GW-I-503
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_503_a_desktop_that_goes_by_itself_is_not_taken_over(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        stopping(f, async |_| {
            f.clock.freeze();
            f.clock.observed().await?;
            f.clock.observed().await?;
            f.clock.advance(Duration::from_mins(10));
            Ok(())
        })
        .await
    })
    .await
}

/// Fails when `text` gives control: a stopping Desktop must not.
fn given(text: &str) -> TestResult {
    let said: Value = serde_json::from_str(text)?;
    if said["holder"] == "you" {
        return Err("a stopping Desktop was given to its person".into());
    }
    Ok(())
}

/// The close `page` gets instead of control.
async fn refused(page: &mut Socket) -> Result<(u16, String)> {
    tokio::time::timeout(liveness(), async {
        while let Some(message) = page.next().await {
            match message? {
                Message::Close(Some(close)) => {
                    return Ok((close.code.into(), close.reason.to_string()));
                }
                Message::Text(text) => given(&text)?,
                _ => {}
            }
        }
        Err("the page's line ended without a reason".into())
    })
    .await
    .map_err(|_| "neither refused nor given")?
}
