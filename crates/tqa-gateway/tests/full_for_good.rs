//! A workspace that is over its limit (found by reading on 27 Dec 2026).
//! - GW-I-689, GW-I-692: in a microVM the gateway counts how much of the disk's image was ever used, which freeing doesn't
//!   lower. The image is its own hard limit, so that count refuses nothing: neither a copy nor a turn that no person sent.
//!   Before, a workspace once past its limit was full for good: no watcher and no other task woke its agent any more.
//! - GW-I-691: on Docker, where the count is what the files take, a watcher's report waits while the workspace is full, in
//!   the task's list with its reason, and goes once there is room. Before, it was dropped and only the log said so.
//! - GW-I-700: a page opened later isn't told that such a report failed, or that a message was lost.
//! - GW-I-701: a report that starts to wait while the gateway looks for room is looked at again.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::BTreeMap,
    io::{Seek, SeekFrom, Write},
    time::Duration,
};
use support::{Fixture, TestResult, call, workspace_link as link};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{ClientFrame, ConversationId, Event, SandboxState, ServerFrame, TurnOrigin};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MIB: u64 = 1 << 20;
/// The words a page of 18.6.4 knows in a waiting message's `reason`, a closed list (ADR-0026's note of 25 Dec 2026).
const REASONS_OF_1864: [&str; 5] = [
    "run_failed",
    "run_cancelled",
    "sandbox_failed",
    "runtime_start_failed",
    "decision_engine_unavailable",
];
/// Long enough for the gateway to have done what it was going to do.
const QUIET: Duration = Duration::from_secs(2);

/// Tasks in microVMs with a limit of 1 MiB, or on Docker.
fn small(microvm: bool) -> String {
    let limit = "[workspaces]\nquota_bytes=1048576\n";
    if microvm {
        format!(
            "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n{limit}",
            "b".repeat(64)
        )
    } else {
        limit.to_owned()
    }
}

/// The size the gateway took when the task's last sandbox ended.
async fn counted(f: &Fixture, id: &ConversationId, bytes: u64) -> TestResult {
    let changed = sqlx::query(
        "UPDATE workspaces w SET size_bytes = $2, size_measured_at = CURRENT_TIMESTAMP FROM conversations c \
         WHERE c.workspace_id = w.id AND c.id = $1",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .bind(i64::try_from(bytes)?)
    .execute(&f.pool)
    .await?;
    assert_eq!(changed.rows_affected(), 1);
    Ok(())
}

fn wake(seq: u64, line: &str) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event: Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec![line.into()],
            left_out: 0,
            exit: None,
        },
    }
}

// TEST: GW-I-689
/// The image of a workspace with a 1 MiB limit is 129 MiB, as the backend makes it. 2 MiB of it were used once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_689_a_microvms_workspace_is_copied_however_much_was_ever_used(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &small(true), async |f| {
        let (_, cookie) = f.admin().await?;
        let body = json!({"name": "Source"});
        let made = Some("source");
        let (status, source) = call(
            f,
            Method::POST,
            "/api/v1/workspaces",
            &cookie,
            (Some(body), made),
        )
        .await?;
        assert_eq!(status, 201, "{source}");
        let source = source["id"].as_str().ok_or("id")?.to_owned();
        let images = f.config_storage_root().join("workspaces");
        let image = images.join(format!("{source}.ext4"));
        let mut file = std::fs::File::create_new(&image)?;
        file.set_len(129 * MIB)?;
        file.seek(SeekFrom::Start(8 * MIB))?;
        file.write_all(&vec![7; 2 << 20])?;
        file.sync_all()?;

        let path = format!("/api/v1/workspaces/{source}/fork");
        let body = json!({"name": "Copy"});
        let (status, copy) =
            call(f, Method::POST, &path, &cookie, (Some(body), Some("copy"))).await?;
        assert_eq!(status, 202, "{copy}");
        let copy = copy["id"].as_str().ok_or("copy")?.to_owned();
        let settled: Value = tokio::time::timeout(support::liveness(), async {
            loop {
                let path = format!("/api/v1/workspaces/{copy}");
                let (_, body) = call(f, Method::GET, &path, &cookie, (None, None)).await?;
                if body["state"] != "forking" {
                    return Ok::<_, Box<dyn std::error::Error>>(body);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await??;
        assert_eq!(settled["state"], "ready", "{settled}");
        let copied = images.join(format!("{copy}.ext4"));
        assert_eq!(std::fs::read(copied)?, std::fs::read(image)?);
        Ok(())
    })
    .await
}

// TEST: GW-I-692
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_692_a_watcher_and_another_task_wake_a_microvms_task_whatever_was_ever_used(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &small(true),
        async |f| {
            let (owner, _) = f.admin().await?;
            let task = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&task).await?;
            counted(f, &task.id, 100 * MIB).await?;

            runtime
                .send_live(&wake(1, "Anna: is the shop open?"))
                .await?;
            // The gateway asks a microVM for the list of its files first, for the page's changes.
            let mut turn = runtime.try_action(support::liveness()).await?;
            while let Some(ClientFrame::WorkspaceRequest { request_id, op }) = &turn {
                link::answer(&mut runtime, *request_id, op, &BTreeMap::new()).await?;
                turn = runtime.try_action(support::liveness()).await?;
            }
            let Some(ClientFrame::UserMessage { text, origin, .. }) = turn else {
                return Err(format!("the watcher's report woke nobody: {turn:?}").into());
            };
            assert!(
                matches!(origin.as_deref(), Some(TurnOrigin::Watcher { .. })),
                "{origin:?}"
            );
            assert!(text.contains("Anna: is the shop open?"), "{text}");

            let other = f.conversation(owner.id).await?;
            let _other = f.runtime(&other).await?;
            let token = f.backend.token(&other.id).ok_or("no token")?;
            let sent = f
                .client
                .post(f.url(&format!("/runtime/tasks/{}/messages", task.id)))
                .bearer_auth(token.expose_secret())
                .header("Idempotency-Key", "call-1")
                .json(&json!({"text": "A quote, please.", "attachments": []}))
                .send()
                .await?;
            assert_eq!(sent.status(), 200, "{}", sent.text().await?);
            Ok(())
        },
    ))
    .await
}

/// The task's waiting list, as the page reads it.
async fn listed(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<Value>> {
    let path = format!("/api/v1/conversations/{id}/messages/queued");
    let body: Value = f.get(&path, cookie).await?.json().await?;
    Ok(body["items"].as_array().ok_or("items")?.clone())
}

// TEST: GW-I-691
/// Nobody may be looking: the report itself waits, so whoever opens the page later reads it, and why it waits.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_691_a_report_waits_for_room_in_a_full_workspace(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &small(false),
        async |f| {
            let (owner, cookie) = f.admin().await?;
            let task = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&task).await?;
            counted(f, &task.id, 300 * MIB).await?;
            let lines = ["Anna: is the shop open?", "Anna: hello?"];
            for (seq, line) in (1..).zip(lines) {
                runtime.send_live(&wake(seq, line)).await?;
            }
            f.until_sequence(&task.id, 2).await?;
            let turn = runtime.try_action(QUIET).await?;
            assert!(
                turn.is_none(),
                "control: no turn while it is full: {turn:?}"
            );

            // The page, opened now for the first time.
            let waiting = listed(f, &cookie, &task.id).await?;
            assert!(
                !waiting.is_empty(),
                "the reports are gone, and nobody was told"
            );
            for item in &waiting {
                assert_eq!(item["origin"]["watcher"], "w1", "{item}");
                assert_ne!(item["state"], "dropped", "{item}");
                // Never in `reason`: a page of 18.6.4 left open refuses the whole list at a word there it doesn't know.
                assert_eq!(item["cause"], "workspace_quota", "why it waits: {item}");
                if let Some(reason) = item.get("reason") {
                    let reason = reason.as_str().ok_or("reason")?;
                    assert!(REASONS_OF_1864.contains(&reason), "{item}");
                }
            }

            // Room again: one turn with both, in their order, as reports that wait together go (GW-I-423).
            counted(f, &task.id, 0).await?;
            let Some(ClientFrame::UserMessage { text, .. }) =
                runtime.try_action(support::liveness()).await?
            else {
                return Err("the reports didn't go once there was room".into());
            };
            let places = lines.map(|line| text.find(line));
            assert!(
                places[0].is_some() && places[0] < places[1],
                "both, in their order: {text}"
            );
            Ok(())
        },
    ))
    .await
}

/// The two reports of a full workspace, as the task's list has them.
async fn two_waiting(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    runtime: &mut support::runtime::Runtime,
) -> Result<Vec<Value>> {
    counted(f, id, 300 * MIB).await?;
    for (seq, line) in (1..).zip(["Anna: is the shop open?", "Anna: hello?"]) {
        runtime.send_live(&wake(seq, line)).await?;
    }
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        let waiting = listed(f, cookie, id).await?;
        if waiting.len() == 2 {
            return Ok(waiting);
        }
        if tokio::time::Instant::now() > deadline {
            return Err(format!("never waited: {waiting:?}").into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Long enough for two looks for room.
const LOOKS: Duration = Duration::from_secs(12);

// TEST: GW-I-691
/// Its watcher was stopped while its reports waited: they are withdrawn once there is room, as those behind a run are
/// (GW-I-423).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_691_a_stopped_watcher_s_reports_go_with_it(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &small(false),
        async |f| {
            let (owner, cookie) = f.admin().await?;
            let task = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&task).await?;
            two_waiting(f, &cookie, &task.id, &mut runtime).await?;
            runtime
                .send_live(&ServerFrame::Event {
                    seq: 3.into(),
                    run_id: None,
                    step: None,
                    ts: "2026-01-01T00:00:00Z".into(),
                    event: Event::WatcherEnded {
                        watcher: "w1".into(),
                        reason: tqa_types::WatcherEndReason::StoppedByPerson,
                        status: None,
                    },
                })
                .await?;
            f.until_sequence(&task.id, 3).await?;
            counted(f, &task.id, 0).await?;
            let turn = runtime.try_action(LOOKS).await?;
            assert!(turn.is_none(), "a stopped watcher's report went: {turn:?}");
            assert_eq!(listed(f, &cookie, &task.id).await?, Vec::<Value>::new());
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-691
/// The person's Cancel throws a waiting report away, and only that one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_691_a_person_cancels_a_report_that_waits_for_room(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &small(false),
        async |f| {
            let (owner, cookie) = f.admin().await?;
            let task = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&task).await?;
            let waiting = two_waiting(f, &cookie, &task.id, &mut runtime).await?;
            let first = waiting[0]["id"].as_str().ok_or("id")?;
            let path = format!("/api/v1/conversations/{}/messages/queued/{first}", task.id);
            let (status, body) = call(f, Method::DELETE, &path, &cookie, (None, None)).await?;
            assert_eq!(status, 204, "{body}");
            assert_eq!(listed(f, &cookie, &task.id).await?, waiting[1..]);
            counted(f, &task.id, 0).await?;
            let Some(ClientFrame::UserMessage { text, .. }) =
                runtime.try_action(support::liveness()).await?
            else {
                return Err("the other report didn't go once there was room".into());
            };
            assert!(
                text.contains("Anna: hello?") && !text.contains("is the shop open"),
                "{text}"
            );
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-691
/// Turns that failed before, for any reason there is, never come alive because a workspace has room; one that waits for
/// room does after a restart of the gateway too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_691_only_what_waits_for_room_goes_also_after_a_restart(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting_with(pool, None, &small(false), async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        two_waiting(f, &cookie, &task.id, &mut runtime).await?;
        // As an older gateway left them: a copy of the first report for each reason a turn could fail for, held or not.
        let copies = sqlx::query(
            "INSERT INTO idempotency (key,user_id,route,response_status,response_body,body_hash,conversation_id,queued_frame,execution_status,execution_error,held) \
             SELECT 'old:'||reason||r.held, user_id, route, response_status, response_body, body_hash, conversation_id, queued_frame, 'failed', reason, r.held \
             FROM (SELECT * FROM idempotency WHERE conversation_id=$1 ORDER BY ordinal LIMIT 1) i, \
             unnest(ARRAY['sandbox_failed','runtime_start_failed','decision_engine_unavailable','run_failed','run_cancelled']) AS reason, \
             (VALUES (true),(false)) AS r(held)",
        )
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?;
        assert_eq!(copies.rows_affected(), 10);
        drop(runtime);
        f.restart().await?;
        counted(f, &task.id, 0).await?;
        let deadline = tokio::time::Instant::now() + support::liveness();
        let id = Uuid::parse_str(task.id.as_str())?;
        loop {
            let left: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM idempotency WHERE conversation_id=$1 AND execution_status='failed' AND execution_error IS NULL",
            )
            .bind(id)
            .fetch_one(&f.pool)
            .await?;
            if left == 0 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                return Err("what waited for room before the restart still does".into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let old: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM idempotency WHERE conversation_id=$1 AND starts_with(key,'old:') AND execution_status='failed'",
        )
        .bind(id)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(old, 10, "turns that failed long ago came alive");
        Ok(())
    }))
    .await
}

// TEST: GW-I-691
/// However long there is no room, the clean-up of old answers leaves what waits for it alone.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_691_a_report_waits_longer_than_answers_are_kept(pool: PgPool) -> TestResult {
    let config = format!("{}[limits]\nidempotency_purge_seconds=1\n", small(false));
    Box::pin(support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let waiting = two_waiting(f, &cookie, &task.id, &mut runtime).await?;
        sqlx::query("UPDATE idempotency SET created_at = created_at - INTERVAL '25 hours'")
            .execute(&f.pool)
            .await?;
        // An old answer that goes shows that the clean-up ran.
        sqlx::query(
            "INSERT INTO idempotency (key,user_id,route,response_status,response_body,created_at) \
             VALUES ('sweep-witness',$1,'witness',202,'{}',CURRENT_TIMESTAMP - INTERVAL '25 hours')",
        )
        .bind(owner.id)
        .execute(&f.pool)
        .await?;
        let deadline = tokio::time::Instant::now() + support::liveness();
        while sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM idempotency WHERE key = 'sweep-witness')",
        )
        .fetch_one(&f.pool)
        .await?
        {
            if tokio::time::Instant::now() > deadline {
                return Err("the clean-up never ran".into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let left = listed(f, &cookie, &task.id).await?;
        assert_eq!(left.len(), waiting.len(), "{left:?}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-691
/// Its person is switched off while its reports wait: they are withdrawn as every other waiting turn, and don't come back
/// with the person.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_691_reports_that_wait_for_room_go_with_their_persons_access(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &small(false),
        async |f| {
            let (_, admin) = f.admin().await?;
            let (person, cookie) = f.member("person@example.invalid").await?;
            let task = f.conversation(person.id).await?;
            let mut runtime = f.runtime(&task).await?;
            two_waiting(f, &cookie, &task.id, &mut runtime).await?;
            let path = format!("/api/v1/users/{}", person.id);
            for disabled in [true, false] {
                let body = json!({"disabled": disabled});
                let (status, body) =
                    call(f, Method::PATCH, &path, &admin, (Some(body), None)).await?;
                assert_eq!(status, 200, "{body}");
            }
            let states: Vec<String> = sqlx::query_scalar(
                "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND starts_with(key, 'watcher-wake:')",
            )
            .bind(Uuid::parse_str(task.id.as_str())?)
            .fetch_all(&f.pool)
            .await?;
            assert_eq!(states, ["cancelled", "cancelled"]);
            Ok(())
        },
    ))
    .await
}

/// Another turn of the task, newer than all it has: a copy of its first one, `failed` for `reason`, or waiting for room.
async fn newer(f: &Fixture, id: &ConversationId, key: &str, reason: Option<&str>) -> TestResult {
    let made = sqlx::query(
        "INSERT INTO idempotency (key,user_id,route,response_status,response_body,body_hash,conversation_id,queued_frame,execution_status,execution_error,held) \
         SELECT $2, user_id, route, response_status, response_body, body_hash, conversation_id, queued_frame, 'failed', $3, $3 IS NULL \
         FROM idempotency WHERE conversation_id=$1 ORDER BY ordinal LIMIT 1",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .bind(key)
    .bind(reason)
    .execute(&f.pool)
    .await?;
    assert_eq!(made.rows_affected(), 1);
    Ok(())
}

// TEST: GW-I-700
/// The task's environment ends while its reports wait. A page opened then was told that the last message wasn't
/// delivered and should be sent again: nothing had failed. A message that did fail is still told, also behind a report.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_700_a_report_that_waits_for_room_is_no_failure(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &small(false),
        async |f| {
            let (owner, cookie) = f.admin().await?;
            let task = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&task).await?;
            two_waiting(f, &cookie, &task.id, &mut runtime).await?;
            let lost = f.backend.list().await?.pop().ok_or("no sandbox")?;
            f.backend.lose(&lost).await?;
            drop(runtime);
            let id = Uuid::parse_str(task.id.as_str())?;
            tokio::time::timeout(support::liveness(), async {
                while sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM sandbox_instances WHERE conversation_id=$1)",
                )
                .bind(id)
                .fetch_one(&f.pool)
                .await?
                {
                    // Whoever waits for the clock looks again: a loss is noticed on such a look.
                    f.clock.changes();
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Ok::<_, sqlx::Error>(())
            })
            .await??;
            assert_eq!(listed(f, &cookie, &task.id).await?.len(), 2, "control");
            let page = f.stream(&task.id, &cookie, 0).await?;
            assert_eq!(page.initial, SandboxState::Destroyed);

            newer(f, &task.id, "a-message", Some("sandbox_failed")).await?;
            let page = f.stream(&task.id, &cookie, 0).await?;
            assert_eq!(page.initial, SandboxState::Failed, "a message failed");
            newer(f, &task.id, "a-report", None).await?;
            let page = f.stream(&task.id, &cookie, 0).await?;
            assert_eq!(page.initial, SandboxState::Failed, "it still did");
            Ok(())
        },
    ))
    .await
}

/// Waits until the look for room stands at a task whose row this test holds.
async fn look_stands(f: &Fixture) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' \
             AND query LIKE 'SELECT state FROM conversations WHERE id=$1 FOR UPDATE%')",
        )
        .fetch_one(&f.pool)
        .await?
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, sqlx::Error>(())
    })
    .await
    .map_err(|_| "the look never came to the task with room")??;
    Ok(())
}

/// Waits until a turn of the task waits for room.
async fn one_waits(f: &Fixture, id: &ConversationId) -> TestResult {
    let id = Uuid::parse_str(id.as_str())?;
    tokio::time::timeout(support::liveness(), async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM idempotency WHERE conversation_id=$1 AND execution_status='failed' AND execution_error IS NULL AND held)",
        )
        .bind(id)
        .fetch_one(&f.pool)
        .await?
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, sqlx::Error>(())
    })
    .await
    .map_err(|_| "the report never waited")??;
    Ok(())
}

// TEST: GW-I-701
/// The look for room reads the store once and then goes from task to task. While it stands at the first, whose row this
/// test holds, a report comes for each of the others, for which nothing waited when it read. It took them for tasks with
/// nothing waiting and never looked at them again: their reports waited until the gateway's next start. The look takes the
/// tasks in any order, so there are several others.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_701_a_report_that_comes_during_the_look_is_looked_at_again(
    pool: PgPool,
) -> TestResult {
    let config = format!("{}[sandbox]\nmax_live=16\n", small(false));
    Box::pin(support::run_configured(pool, None, &config, async |f| {
        let (owner, _) = f.admin().await?;
        let mut tasks = Vec::new();
        for _ in 0..7 {
            let task = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&task).await?;
            counted(f, &task.id, 300 * MIB).await?;
            runtime
                .send_live(&wake(1, "Anna: is the shop open?"))
                .await?;
            one_waits(f, &task.id).await?;
            tasks.push((task.id, runtime));
        }
        let (first, _first) = tasks.remove(0);
        let held = Uuid::parse_str(first.as_str())?;
        let mut hold = f.pool.begin().await?;
        sqlx::query("SELECT id FROM conversations WHERE id=$1 FOR UPDATE")
            .bind(held)
            .execute(&mut *hold)
            .await?;
        // At once, so that one look finds both: room for the first, and the others' reports cancelled.
        sqlx::query(
            "WITH cancelled AS (UPDATE idempotency SET execution_status='cancelled' WHERE conversation_id<>$1 AND execution_status='failed') \
             UPDATE workspaces w SET size_bytes=0 FROM conversations c WHERE c.workspace_id=w.id AND c.id=$1",
        )
        .bind(held)
        .execute(&f.pool)
        .await?;
        look_stands(f).await?;
        for (id, runtime) in &mut tasks {
            runtime.send_live(&wake(2, "Anna: hello?")).await?;
            one_waits(f, id).await?;
        }
        hold.rollback().await?;

        for (id, runtime) in &mut tasks {
            counted(f, id, 0).await?;
            let Some(ClientFrame::UserMessage { text, .. }) =
                runtime.try_action(support::liveness()).await?
            else {
                return Err("a report still waits, and there is room".into());
            };
            assert!(text.contains("Anna: hello?"), "{text}");
        }
        Ok(())
    }))
    .await
}

// TEST: GW-I-704
/// A report that waits for room and that the look never heard of: its commit reached the database, and the gateway had given
/// up on the answer. It waited until the gateway's next start.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_704_a_report_stored_behind_the_gateways_back_is_found(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &small(false),
        async |f| {
            let (owner, cookie) = f.admin().await?;
            let known = f.conversation(owner.id).await?;
            let mut runtime = f.runtime(&known).await?;
            two_waiting(f, &cookie, &known.id, &mut runtime).await?;
            // The look has read the store by now: it asks for these two.
            let unheard = f.conversation(owner.id).await?;
            let mut other = f.runtime(&unheard).await?;
            let made = sqlx::query(
                "INSERT INTO idempotency (key,user_id,route,response_status,response_body,body_hash,conversation_id,queued_frame,execution_status,held) \
                 SELECT 'unheard', user_id, replace(route,$1::uuid::text,$2::uuid::text), response_status, response_body, body_hash, $2, queued_frame, 'failed', true \
                 FROM idempotency WHERE conversation_id=$1 ORDER BY ordinal LIMIT 1",
            )
            .bind(Uuid::parse_str(known.id.as_str())?)
            .bind(Uuid::parse_str(unheard.id.as_str())?)
            .execute(&f.pool)
            .await?;
            assert_eq!(made.rows_affected(), 1);
            f.clock.freeze();
            f.clock.advance(Duration::from_mins(5));
            let Some(ClientFrame::UserMessage { text, .. }) =
                other.try_action(support::liveness()).await?
            else {
                return Err("the report was never found".into());
            };
            assert!(text.contains("Anna: is the shop open?"), "{text}");
            Ok(())
        },
    ))
    .await
}
