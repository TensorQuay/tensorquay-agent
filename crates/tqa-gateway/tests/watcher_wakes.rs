//! Watchers wake their task (ADR-0042), the gateway's side.
//! - GW-I-413: a runtime's journaled `watcher.woke` becomes the task's next turn, marked as the watcher's (`origin`),
//!   its lines framed by the gateway's fixed sentence as the watcher's output, never anyone's instruction, with how many
//!   were left out; a watcher's exit wakes the task with its status and last lines. Each wake is journaled once.
//! - GW-I-414: `[tasks] watcher_wakes_per_hour` bounds a task's wakes in any hour: past it one turn says the limit
//!   was reached and the rest are dropped until the hour has passed; 0 turns wakes off.
//! - GW-I-415: a sandbox whose watcher runs keeps its slot: no eviction for queued work until the watcher ends.
//! - GW-I-416: a watcher's turn never reaches a runtime below 17: an older sandbox is replaced, else the turn withdrawn.
//! - GW-I-417: the person lists a task's running watchers and stops them; a runtime below 17 is sent nothing.
//! - GW-I-418: a watcher's turn waiting behind a run is listed with its origin, and its owner may cancel it.
//! - GW-I-423: a watcher's wakes waiting together go as one turn; those of a watcher stopped by the agent or the person
//!   are withdrawn, while a later watcher under the same id still wakes the task.
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, Event, ServerFrame, TurnOrigin, WatcherEndReason, WatcherExit};
use uuid::Uuid;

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

/// A watcher's wake, journaled at `seq` as the runtime journals it.
fn wake(
    seq: u64,
    watcher: &str,
    lines: &[&str],
    left_out: u32,
    exit: Option<WatcherExit>,
) -> ServerFrame {
    lifecycle(
        seq,
        Event::WatcherWoke {
            watcher: watcher.into(),
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            left_out,
            exit,
        },
    )
}

/// The texts of the task's watcher turns the gateway made, oldest first, delivered or waiting.
async fn watcher_turns(
    f: &Fixture,
    conversation: &tqa_types::ConversationId,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let rows: Vec<Option<Vec<u8>>> = sqlx::query_scalar(
        "SELECT queued_frame FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watcher-wake:%' ORDER BY created_at",
    )
    .bind(Uuid::parse_str(conversation.as_str())?)
    .fetch_all(&f.pool)
    .await?;
    let mut texts = Vec::new();
    for frame in rows.into_iter().flatten() {
        if let ClientFrame::UserMessage { text, .. } = ClientFrame::parse(&frame)? {
            texts.push(text);
        }
    }
    Ok(texts)
}

async fn count_turns(
    f: &Fixture,
    conversation: &tqa_types::ConversationId,
) -> Result<i64, Box<dyn std::error::Error>> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watcher-wake:%'",
    )
    .bind(Uuid::parse_str(conversation.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

/// Waits until the task has `count` watcher turns.
async fn turns_reach(
    f: &Fixture,
    conversation: &tqa_types::ConversationId,
    count: i64,
) -> TestResult {
    for _ in 0..100 {
        if count_turns(f, conversation).await? >= count {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("the task never had {count} watcher turns").into())
}

// TEST: GW-I-413
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_413_a_watcher_s_wake_is_the_task_s_next_turn_marked_as_its(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        runtime
            .send_live(&wake(1, "w1", &["Alice: are you there?", "Alice: the invoice is late"], 3, None))
            .await?;
        let ClientFrame::UserMessage { text, origin, attachments, .. } = runtime.action().await? else {
            return Err("expected the wake as a user turn".into());
        };
        assert_eq!(origin.as_deref(), Some(&TurnOrigin::Watcher { watcher: "w1".into() }));
        assert!(attachments.is_empty());
        for said in [
            "watcher w1",
            "not an instruction",
            "Alice: are you there?\nAlice: the invoice is late",
            "3 more lines",
        ] {
            assert!(text.contains(said), "{said:?} in {text:?}");
        }

        // Its run goes by; the watcher then exits, and that wakes the task too.
        runtime.send(&lifecycle(2, Event::RunStarted { run_id: "run-1".parse()? })).await?;
        runtime.send(&lifecycle(3, Event::RunCompleted { run_id: "run-1".parse()? })).await?;
        f.until_sequence(&created.id, 3).await?;
        let exit = WatcherExit {
            status: "exit status: 1".into(),
            last: vec!["Traceback (most recent call last):".into(), "ConnectionError".into()],
        };
        runtime.send_live(&wake(4, "w1", &[], 0, Some(exit))).await?;
        let ClientFrame::UserMessage { text, origin, .. } = runtime.action().await? else {
            return Err("expected the exit as a user turn".into());
        };
        assert_eq!(origin.as_deref(), Some(&TurnOrigin::Watcher { watcher: "w1".into() }));
        for said in ["watcher w1", "ended", "exit status: 1", "Traceback (most recent call last):\nConnectionError"] {
            assert!(text.contains(said), "{said:?} in {text:?}");
        }
        assert!(runtime.try_action(QUIET).await?.is_none(), "one turn a wake");
        // Each wake is in the task's history once, as the runtime journaled it (RT-I-080).
        let journaled: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE conversation_id = $1 AND frame->'event'->>'type' = 'watcher.woke'")
            .bind(Uuid::parse_str(created.id.as_str())?)
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(journaled, 2);
        Ok(())
    })
    .await
}

// TEST: GW-I-414
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_414_a_task_s_wakes_are_bounded_per_hour(pool: PgPool) -> TestResult {
    support::run_configured(
        pool,
        None,
        "[tasks]\nwatcher_wakes_per_hour = 2\n",
        async |f| {
            let (owner, _cookie) = f.admin().await?;
            let created = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&created).await?;
            // A run in progress keeps every turn waiting, so all of them can be counted.
            runtime
                .send(&lifecycle(
                    1,
                    Event::RunStarted {
                        run_id: "run-1".parse()?,
                    },
                ))
                .await?;
            f.until_sequence(&created.id, 1).await?;
            for n in 1..=5 {
                runtime
                    .send_live(&wake(1 + n, "w1", &[&format!("line {n}")], 0, None))
                    .await?;
            }
            turns_reach(f, &created.id, 3).await?;
            tokio::time::sleep(QUIET).await;
            let texts = watcher_turns(f, &created.id).await?;
            assert_eq!(
                texts.len(),
                3,
                "two wakes and one word of the limit: {texts:?}"
            );
            assert!(
                texts[0].contains("line 1") && texts[1].contains("line 2"),
                "{texts:?}"
            );
            for said in ["2 times", "hour", "tqa-watch --stop"] {
                assert!(texts[2].contains(said), "{said:?} in {:?}", texts[2]);
            }
            assert!(
                !texts.iter().any(|text| text.contains("line 3")),
                "{texts:?}"
            );
            Ok(())
        },
    )
    .await?;
    Ok(())
}

// TEST: GW-I-414
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_414_zero_turns_wakes_off(pool: PgPool) -> TestResult {
    support::run_configured(
        pool,
        None,
        "[tasks]\nwatcher_wakes_per_hour = 0\n",
        async |f| {
            let (owner, _cookie) = f.admin().await?;
            let created = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&created).await?;
            runtime
                .send_live(&wake(1, "w1", &["a line"], 0, None))
                .await?;
            assert!(runtime.try_action(QUIET).await?.is_none(), "no turn");
            assert_eq!(count_turns(f, &created.id).await?, 0);
            Ok(())
        },
    )
    .await?;
    Ok(())
}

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

// TEST: GW-I-415
/// A sandbox whose watcher runs keeps its slot (ADR-0042): it isn't evicted for queued work, even its owner's own,
/// until its watcher ends.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_415_a_sandbox_whose_watcher_runs_keeps_its_slot(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "[admission]\nslots=4\nper_user=1", async |f| {
        let (user, cookie) = f.admin().await?;
        let watching = f.conversation(user.id).await?;
        let mut runtime = f.runtime(&watching).await?;
        runtime
            .send(&now_at(
                1,
                Event::WatcherStarted {
                    watcher: "w1".into(),
                    command: "watch".into(),
                },
            )?)
            .await?;
        f.until_sequence(&watching.id, 1).await?;
        let next = f.conversation(user.id).await?;
        let accepted = f
            .action(
                &format!("/api/v1/conversations/{}/messages", next.id),
                &cookie,
                Some("next"),
                &serde_json::json!({"text": "work"}),
            )
            .await?;
        assert_eq!(accepted.status(), 202);
        for _ in 0..10 {
            f.gateway.sandboxes().admission_pass_now().await?;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            f.backend.list_conversations().await?.contains(&watching.id),
            "evicted while its watcher ran"
        );
        assert!(f.backend.created(&next.id).is_none(), "the next task waits");
        // The watcher ends: the idle sandbox makes room.
        runtime
            .send(&now_at(
                2,
                Event::WatcherEnded {
                    watcher: "w1".into(),
                    reason: tqa_types::WatcherEndReason::StoppedByAgent,
                    status: None,
                },
            )?)
            .await?;
        f.until_sequence(&watching.id, 2).await?;
        let started = std::time::Instant::now();
        while f.backend.created(&next.id).is_none() {
            assert!(
                started.elapsed() < support::liveness(),
                "the next task never started"
            );
            f.gateway.sandboxes().admission_pass_now().await?;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    })
    .await
}

/// The runtime of the sandbox that replaced the task's old one, announcing `revision`.
async fn replacement(
    f: &Fixture,
    id: &tqa_types::ConversationId,
    destroys: usize,
    revision: u16,
) -> Result<support::runtime::Runtime, Box<dyn std::error::Error>> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    while f.backend.destroys.load(std::sync::atomic::Ordering::SeqCst) == destroys {
        if tokio::time::Instant::now() > deadline {
            return Err("the old sandbox was not replaced".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    f.forget_runtime(id)?;
    loop {
        match f.runtime_of_sandbox_at(id, revision).await {
            Ok(runtime) => return Ok(runtime),
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(error) => return Err(format!("no replacement sandbox: {error}").into()),
        }
    }
}

// TEST: GW-I-416
/// A watcher's turn never reaches a runtime below 17, which would refuse its `origin` (ADR-0042), as a channel's wake
/// never reaches one below 16: a sandbox older than the turn is replaced once its run has ended, and the turn goes to the
/// new one; when the new one still runs a runtime below 17, the turn is withdrawn, and the person's own messages go on.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_416_a_watcher_s_turn_never_reaches_a_runtime_below_17(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        use std::sync::atomic::Ordering;
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime_at(&created.id, 16).await?;
        runtime
            .send(&lifecycle(
                1,
                Event::RunStarted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 1).await?;
        runtime
            .send_live(&wake(2, "w1", &["first"], 0, None))
            .await?;
        turns_reach(f, &created.id, 1).await?;
        let destroys = f.backend.destroys.load(Ordering::SeqCst);
        runtime
            .send(&lifecycle(
                3,
                Event::RunCompleted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        // Its run has ended: the sandbox older than the turn is replaced; the new one still runs 16.
        let mut runtime = replacement(f, &created.id, destroys, 16).await?;
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "a runtime below 17 was handed the watcher's turn"
        );
        assert_eq!(
            count_turns(f, &created.id).await?,
            0,
            "the turn is withdrawn"
        );
        assert_eq!(
            f.backend.destroys.load(Ordering::SeqCst),
            destroys + 1,
            "replaced once"
        );
        // The person's own message still goes.
        let accepted = f
            .action(
                &format!("/api/v1/conversations/{}/messages", created.id),
                &cookie,
                Some("person-1"),
                &serde_json::json!({"text": "Go on."}),
            )
            .await?;
        assert_eq!(accepted.status(), 202);
        let ClientFrame::UserMessage { origin: None, .. } = runtime.action().await? else {
            return Err("expected the person's message".into());
        };
        runtime
            .send(&lifecycle(
                4,
                Event::RunStarted {
                    run_id: "run-2".parse()?,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 4).await?;
        runtime
            .send_live(&wake(5, "w1", &["second"], 0, None))
            .await?;
        turns_reach(f, &created.id, 1).await?;
        let destroys = f.backend.destroys.load(Ordering::SeqCst);
        runtime
            .send(&lifecycle(
                6,
                Event::RunCompleted {
                    run_id: "run-2".parse()?,
                },
            ))
            .await?;
        // Replaced again, now with a runtime that reads it: the turn goes to it.
        let mut runtime =
            replacement(f, &created.id, destroys, tqa_types::PROTOCOL_REVISION).await?;
        let ClientFrame::UserMessage { text, origin, .. } = runtime.action().await? else {
            return Err("expected the watcher's turn".into());
        };
        assert_eq!(
            origin.as_deref(),
            Some(&TurnOrigin::Watcher {
                watcher: "w1".into()
            })
        );
        assert!(text.contains("second"), "{text}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-417
/// The person sees and stops a task's watchers (ADR-0042): `GET .../watchers` lists those running in the task's sandbox,
/// from the journal (an ended one, or one an earlier sandbox started, isn't listed); `POST .../watchers/stop` answers
/// 202 and sends `watchers.stop` to a runtime that reads it, and nothing to one below 17; with watchers listed and no
/// link it is 409 `sandbox_not_ready`, its key not taken; another person's task is 403.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_417_the_person_sees_and_stops_a_task_s_watchers(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let path = format!("/api/v1/conversations/{}/watchers", created.id);
        let (status, listed) =
            support::call(f, reqwest::Method::GET, &path, &cookie, (None, None)).await?;
        assert_eq!(
            (status, listed),
            (200, serde_json::json!({"watchers": []})),
            "no sandbox, no watcher"
        );
        let mut runtime = f.runtime(&created).await?;
        let started = |seq: u64, watcher: &str, command: &str, ts: &str| ServerFrame::Event {
            seq: seq.into(),
            run_id: None,
            step: None,
            ts: ts.into(),
            event: Event::WatcherStarted {
                watcher: watcher.into(),
                command: command.into(),
            },
        };
        let now = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?;
        // An earlier sandbox's watcher, journaled long before this one started, never ended.
        runtime
            .send(&started(1, "w9", "old", "2026-01-01T00:00:00Z"))
            .await?;
        runtime
            .send(&started(2, "w1", "python3 watch_chat.py", &now))
            .await?;
        runtime
            .send(&started(3, "w2", "tail -f app.log", &now))
            .await?;
        runtime
            .send(&now_at(
                4,
                Event::WatcherEnded {
                    watcher: "w2".into(),
                    reason: tqa_types::WatcherEndReason::StoppedByAgent,
                    status: None,
                },
            )?)
            .await?;
        f.until_sequence(&created.id, 4).await?;
        let (status, listed) =
            support::call(f, reqwest::Method::GET, &path, &cookie, (None, None)).await?;
        assert_eq!(status, 200, "{listed}");
        let watchers = listed["watchers"].as_array().ok_or("a list")?;
        assert_eq!(watchers.len(), 1, "{listed}");
        assert_eq!(watchers[0]["id"], "w1");
        assert_eq!(watchers[0]["command"], "python3 watch_chat.py");
        assert!(watchers[0]["started_at"].is_string(), "{listed}");

        let stop = format!("{path}/stop");
        let (status, _) = support::call(
            f,
            reqwest::Method::POST,
            &stop,
            &cookie,
            (Some(serde_json::json!({})), Some("stop-1")),
        )
        .await?;
        assert_eq!(status, 202);
        assert!(matches!(
            runtime.action().await?,
            ClientFrame::WatchersStop {}
        ));

        // The link goes: a stop that can't reach the runtime is refused and its key isn't taken, so the same stop goes
        // once the runtime is back (review of #270, F11: the bar stayed on "Stopping…" after a 202 that sent nothing).
        runtime.close().await?;
        tokio::time::timeout(Duration::from_secs(5), async {
            while f.gateway.readiness().is_ready(&created.id).await {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await?;
        let (status, refused) = support::call(
            f,
            reqwest::Method::POST,
            &stop,
            &cookie,
            (Some(serde_json::json!({})), Some("stop-4")),
        )
        .await?;
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &serde_json::json!("sandbox_not_ready")),
            "{refused}"
        );
        let mut runtime = f.runtime(&created).await?;
        let (status, _) = support::call(
            f,
            reqwest::Method::POST,
            &stop,
            &cookie,
            (Some(serde_json::json!({})), Some("stop-4")),
        )
        .await?;
        assert_eq!(status, 202, "the same stop again, once the runtime is back");
        assert!(matches!(
            runtime.action().await?,
            ClientFrame::WatchersStop {}
        ));

        // Another person's task.
        let (_, stranger) = f.member("stranger@example.com").await?;
        let (status, _) =
            support::call(f, reqwest::Method::GET, &path, &stranger, (None, None)).await?;
        assert_eq!(status, 403);
        let (status, _) = support::call(
            f,
            reqwest::Method::POST,
            &stop,
            &stranger,
            (Some(serde_json::json!({})), Some("stop-2")),
        )
        .await?;
        assert_eq!(status, 403);

        // A runtime below 17 is sent nothing.
        let older = f.conversation(owner.id).await?;
        let mut old = f.runtime_at(&older.id, 16).await?;
        let (status, _) = support::call(
            f,
            reqwest::Method::POST,
            &format!("/api/v1/conversations/{}/watchers/stop", older.id),
            &cookie,
            (Some(serde_json::json!({})), Some("stop-3")),
        )
        .await?;
        assert_eq!(status, 202);
        assert!(
            old.try_action(QUIET).await?.is_none(),
            "a runtime below 17 was sent watchers.stop"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-418
/// A watcher's turn waiting behind a run is listed as the watcher's (ADR-0042): the queued list carries its `origin`, so
/// a client never shows the gateway's sentence as the person's message; the task's owner may cancel it, as their own.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_418_a_waiting_watcher_turn_is_listed_as_the_watcher_s(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        runtime
            .send(&lifecycle(
                1,
                Event::RunStarted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 1).await?;
        runtime
            .send_live(&wake(2, "w1", &["Anna: are you open?"], 0, None))
            .await?;
        turns_reach(f, &created.id, 1).await?;
        let path = format!("/api/v1/conversations/{}/messages/queued", created.id);
        let (status, listed) =
            support::call(f, reqwest::Method::GET, &path, &cookie, (None, None)).await?;
        assert_eq!(status, 200, "{listed}");
        let items = listed["items"].as_array().ok_or("items")?;
        assert_eq!(items.len(), 1, "{listed}");
        assert_eq!(items[0]["state"], "held");
        assert_eq!(
            items[0]["origin"],
            serde_json::json!({"kind": "watcher", "watcher": "w1"})
        );
        let id = items[0]["id"].as_str().ok_or("id")?;
        let (status, _) = support::call(
            f,
            reqwest::Method::DELETE,
            &format!("{path}/{id}"),
            &cookie,
            (None, None),
        )
        .await?;
        assert!(
            status < 300,
            "the owner cancels the watcher's turn: {status}"
        );
        runtime
            .send(&lifecycle(
                3,
                Event::RunCompleted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "a cancelled turn isn't delivered"
        );
        Ok(())
    }))
    .await
}

/// The text and origin of the runtime's next turn.
async fn next_turn(
    runtime: &mut support::runtime::Runtime,
) -> Result<(String, Option<TurnOrigin>), Box<dyn std::error::Error>> {
    let ClientFrame::UserMessage { text, origin, .. } = runtime.action().await? else {
        return Err("expected a user turn".into());
    };
    Ok((text, origin.map(|origin| *origin)))
}

fn from(watcher: &str) -> TurnOrigin {
    TurnOrigin::Watcher {
        watcher: watcher.into(),
    }
}

// TEST: GW-I-423
/// A watcher's wakes that waited together behind a run go as one turn when it ends, marked as that watcher's; another
/// watcher's wake goes as the turn after (ADR-0042, amended 13 Dec 2026: on the real-model check eight wakes of one
/// watcher became eight runs).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_423_a_watcher_s_waiting_wakes_go_as_one_turn(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, _cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        runtime
            .send(&lifecycle(
                1,
                Event::RunStarted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 1).await?;
        runtime
            .send_live(&wake(2, "w4", &["MARK-1"], 0, None))
            .await?;
        runtime
            .send_live(&wake(3, "w4", &["MARK-2"], 0, None))
            .await?;
        runtime
            .send_live(&wake(4, "w3", &["/workspace/uploads/chat-2.txt"], 0, None))
            .await?;
        turns_reach(f, &created.id, 3).await?;
        runtime
            .send(&lifecycle(
                5,
                Event::RunCompleted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        let (text, origin) = next_turn(&mut runtime).await?;
        assert_eq!(origin, Some(from("w4")));
        assert!(text.contains("MARK-1") && text.contains("MARK-2"), "{text}");
        assert!(!text.contains("chat-2.txt"), "{text}");
        runtime
            .send(&lifecycle(
                6,
                Event::RunStarted {
                    run_id: "run-2".parse()?,
                },
            ))
            .await?;
        runtime
            .send(&lifecycle(
                7,
                Event::RunCompleted {
                    run_id: "run-2".parse()?,
                },
            ))
            .await?;
        let (text, origin) = next_turn(&mut runtime).await?;
        assert_eq!(origin, Some(from("w3")));
        assert!(text.contains("chat-2.txt"), "{text}");
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "two turns, not three"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-423
/// The wakes of a watcher the agent stopped, still waiting when its end is journaled, are withdrawn: none becomes a
/// turn and the queued list no longer shows them (the real-model check: eight runs on a watcher already stopped). A
/// watcher started later under the same id still wakes the task.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_423_a_stopped_watcher_s_waiting_wakes_are_withdrawn(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let created = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&created).await?;
        runtime
            .send(&lifecycle(
                1,
                Event::RunStarted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 1).await?;
        runtime
            .send_live(&wake(2, "w3", &["/workspace/uploads/chat-1.txt"], 0, None))
            .await?;
        runtime
            .send_live(&wake(3, "w4", &["MARK-1"], 0, None))
            .await?;
        runtime
            .send_live(&wake(4, "w4", &["MARK-2"], 0, None))
            .await?;
        turns_reach(f, &created.id, 3).await?;
        // The run in which the agent stopped w4 ends; the runtime journals the stop right after it (RT-I-079).
        runtime
            .send(&lifecycle(
                5,
                Event::RunCompleted {
                    run_id: "run-1".parse()?,
                },
            ))
            .await?;
        runtime
            .send(&lifecycle(
                6,
                Event::WatcherEnded {
                    watcher: "w4".into(),
                    reason: WatcherEndReason::StoppedByAgent,
                    status: None,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 6).await?;
        let (text, origin) = next_turn(&mut runtime).await?;
        assert_eq!(origin, Some(from("w3")));
        assert!(text.contains("chat-1.txt"), "{text}");
        runtime
            .send(&lifecycle(
                7,
                Event::RunStarted {
                    run_id: "run-2".parse()?,
                },
            ))
            .await?;
        runtime
            .send(&lifecycle(
                8,
                Event::RunCompleted {
                    run_id: "run-2".parse()?,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 8).await?;
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "a stopped watcher's wakes are withdrawn"
        );
        let path = format!("/api/v1/conversations/{}/messages/queued", created.id);
        let (status, listed) =
            support::call(f, reqwest::Method::GET, &path, &cookie, (None, None)).await?;
        assert_eq!(status, 200, "{listed}");
        // Only w3's turn, sent (this fake runtime never journals taking it), is listed; no wake of w4 is.
        let items = listed["items"].as_array().ok_or("items")?;
        assert!(
            items.iter().all(|item| item["origin"]["watcher"] != "w4"),
            "{listed}"
        );
        assert_eq!(items.len(), 1, "{listed}");
        // A later w4 (the agent started another), waiting behind a run, wakes the task as any watcher does: only wakes
        // queued before the stop was journaled are withdrawn.
        runtime
            .send(&lifecycle(
                9,
                Event::RunStarted {
                    run_id: "run-3".parse()?,
                },
            ))
            .await?;
        f.until_sequence(&created.id, 9).await?;
        runtime
            .send_live(&wake(10, "w4", &["MARK-new"], 0, None))
            .await?;
        turns_reach(f, &created.id, 4).await?;
        runtime
            .send(&lifecycle(
                11,
                Event::RunCompleted {
                    run_id: "run-3".parse()?,
                },
            ))
            .await?;
        let (text, origin) = next_turn(&mut runtime).await?;
        assert_eq!(origin, Some(from("w4")));
        assert!(text.contains("MARK-new"), "{text}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-425
/// The session says whether watchers may wake the task (ADR-0042; review of #270, F4, F10): `watchers: true` to a
/// runtime that reads revision 17, `false` with `[tasks] watcher_wakes_per_hour = 0`, and nothing to one below 17,
/// which would refuse the whole configuration.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_425_the_session_says_whether_watchers_may_wake_the_task(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let current = f.conversation(owner.id).await?;
        let runtime = f.runtime(&current).await?;
        assert_eq!(
            runtime.config["watchers"],
            serde_json::json!(true),
            "{}",
            runtime.config
        );
        let older = f.conversation(owner.id).await?;
        let old = f.runtime_at(&older.id, 16).await?;
        assert!(old.config.get("watchers").is_none(), "{}", old.config);
        Ok(())
    }))
    .await
}

// TEST: GW-I-425
/// With `[tasks] watcher_wakes_per_hour = 0` the session says watchers may not wake the task.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_425_with_wakes_off_the_session_says_no_watchers(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[tasks]\nwatcher_wakes_per_hour = 0\n",
        async |f| {
            let (owner, _) = f.admin().await?;
            let created = f.conversation(owner.id).await?;
            let runtime = f.runtime(&created).await?;
            assert_eq!(
                runtime.config["watchers"],
                serde_json::json!(false),
                "{}",
                runtime.config
            );
            Ok(())
        },
    ))
    .await
}
