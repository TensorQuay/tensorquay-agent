//! GW-I-483, what a live runtime learning its new servers must not cost: the sandbox and its running watcher stay
//! (GW-I-605), an upload under way ends well first, a task whose servers didn't change is never disturbed, and a turn
//! goes only to a runtime that was told the servers the task has as it goes out.
#[path = "support/fixture.rs"]
mod support;
use base64::Engine as _;
use futures::SinkExt as _;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{collections::BTreeMap, sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, call, runtime::Runtime, workspace_link as link};
use tqa_types::{
    ClientFrame, ConversationId, Event, ServerFrame, WORKSPACE_CHUNK_BYTES, WorkspaceOp,
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SERVERS: &str = "[[mcp.servers]]\nname='docs'\ncommand='/usr/local/bin/docs-mcp'\nenabled_by_default=true\n\
    [[mcp.servers]]\nname='lint'\ncommand='/usr/local/bin/lint-mcp'\nenabled_by_default=true\n\
    [[connectors]]\nname='tracker'\nurl='https://mcp.tracker.example/mcp'\n";
/// Long enough for several passes of the sandbox's worker.
const QUIET: Duration = Duration::from_secs(1);

/// The servers a session was given, by name.
fn names(config: &Value) -> Vec<String> {
    config["mcp"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// A task of the administrator's with a live, idle runtime.
struct Live {
    id: ConversationId,
    cookie: String,
    runtime: Runtime,
}

async fn live(f: &Fixture) -> Result<Live> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let runtime = f.runtime(&task).await?;
    assert_eq!(names(&runtime.config), ["docs", "lint"]);
    Ok(Live {
        id: task.id,
        cookie,
        runtime,
    })
}

async fn patch(f: &Fixture, live: &Live, change: Value) -> TestResult {
    let path = format!("/api/v1/conversations/{}", live.id);
    let key = Uuid::now_v7().to_string();
    let (status, body) = call(
        f,
        Method::PATCH,
        &path,
        &live.cookie,
        (Some(change), Some(&key)),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    Ok(())
}

async fn message(f: &Fixture, live: &Live, text: &str) -> TestResult {
    let path = format!("/api/v1/conversations/{}/messages", live.id);
    let key = Uuid::now_v7().to_string();
    let sent = f
        .action(&path, &live.cookie, Some(&key), &json!({"text": text}))
        .await?;
    assert_eq!(sent.status(), 202);
    Ok(())
}

/// Waits until the runtime's link has ended; a turn it is given first is the fault these cases look for.
async fn link_ends(runtime: &mut Runtime) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        loop {
            match runtime.try_action(Duration::from_millis(100)).await {
                Ok(Some(ClientFrame::UserMessage { text, .. })) => {
                    return Err(format!("{text:?} went to a runtime told the old servers").into());
                }
                Ok(_) => {}
                Err(_) => return Ok(()),
            }
        }
    })
    .await
    .map_err(|_| "its link never ends")?
}

/// The text of the next message, a snapshot's requests answered with no files on the way.
async fn turn(runtime: &mut Runtime) -> Result<String> {
    tokio::time::timeout(support::liveness_times(2), async {
        loop {
            match runtime.action().await? {
                ClientFrame::UserMessage { text, .. } => return Ok(text),
                ClientFrame::WorkspaceRequest { request_id, op } => {
                    link::answer(runtime, request_id, &op, &BTreeMap::new()).await?;
                }
                _ => {}
            }
        }
    })
    .await
    .map_err(|_| "no message came")?
}

fn now_at(seq: u64, event: Event) -> Result<ServerFrame> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        event,
    })
}

// TEST: GW-I-483
/// The change reaches the runtime by a new registration on the same sandbox: its watcher runs on, and nobody is told that
/// it ended.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_a_running_watcher_outlives_a_change_of_servers(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, SERVERS, async |f| {
        let mut live = live(f).await?;
        let watcher = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "tail -f chat.log".into(),
        };
        live.runtime.send(&now_at(1, watcher)?).await?;
        f.until_sequence(&live.id, 1).await?;
        let sandbox = live.runtime.sandbox.clone();
        patch(f, &live, json!({"mcp_servers": ["docs"]})).await?;
        message(f, &live, "Go on.").await?;
        link_ends(&mut live.runtime).await?;
        let mut again = f.runtime_of_sandbox(&live.id).await?;
        assert_eq!(names(&again.config), ["docs"]);
        assert_eq!(turn(&mut again).await?, "Go on.");
        assert_eq!(again.sandbox, sandbox);
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        let path = format!("/api/v1/conversations/{}/watchers", live.id);
        let (_, listed) = call(f, Method::GET, &path, &live.cookie, (None, None)).await?;
        assert_eq!(listed["watchers"][0]["id"], "w1", "{listed}");
        let told: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key LIKE 'watchers-ended:%'",
        )
        .bind(Uuid::parse_str(live.id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(told, 0);
        Ok(())
    })
    .await
}

// TEST: GW-I-483
/// Nothing changed: two messages, one after the other's run, go over the same link.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_an_unchanged_task_keeps_its_link(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, SERVERS, async |f| {
        let mut live = live(f).await?;
        patch(f, &live, json!({"mcp_servers": ["docs", "lint"]})).await?;
        for (seq, run) in [(1, "one"), (3, "two")] {
            message(f, &live, run).await?;
            assert_eq!(turn(&mut live.runtime).await?, run);
            live.runtime.send(&support::started(seq, run)?).await?;
            let done = Event::RunCompleted {
                run_id: run.parse()?,
            };
            live.runtime.send(&now_at(seq + 1, done)?).await?;
            f.until_sequence(&live.id, seq + 1).await?;
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-483
/// A connector added, and one an administrator switches off, count from the next message too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_connectors_count_from_the_next_message(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, SERVERS, async |f| {
        let mut live = live(f).await?;
        patch(f, &live, json!({"connectors": ["tracker"]})).await?;
        message(f, &live, "one").await?;
        link_ends(&mut live.runtime).await?;
        let mut second = f.runtime_of_sandbox(&live.id).await?;
        assert_eq!(names(&second.config), ["docs", "lint", "tracker"]);
        assert_eq!(turn(&mut second).await?, "one");
        second.send(&support::started(1, "one")?).await?;
        let done = Event::RunCompleted {
            run_id: "one".parse()?,
        };
        second.send(&now_at(2, done)?).await?;
        f.until_sequence(&live.id, 2).await?;

        let off = json!({"url": "https://mcp.tracker.example/mcp", "enabled": false, "version": 1});
        let path = "/api/v1/admin/connectors/tracker";
        let (status, body) = call(f, Method::PUT, path, &live.cookie, (Some(off), None)).await?;
        assert_eq!(status, 200, "{body}");
        message(f, &live, "two").await?;
        link_ends(&mut second).await?;
        let mut third = f.runtime_of_sandbox(&live.id).await?;
        assert_eq!(names(&third.config), ["docs", "lint"]);
        assert_eq!(turn(&mut third).await?, "two");
        Ok(())
    })
    .await
}

// TEST: GW-I-483
/// The same servers by name, one of them with fewer tools: an administrator's new limit counts from the next message too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_a_connector_with_fewer_tools_counts_from_the_next_message(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, SERVERS, async |f| {
        let mut live = live(f).await?;
        patch(f, &live, json!({"connectors": ["tracker"]})).await?;
        message(f, &live, "one").await?;
        link_ends(&mut live.runtime).await?;
        let mut second = f.runtime_of_sandbox(&live.id).await?;
        assert_eq!(second.config["mcp"][2].get("tools"), None, "every tool");
        assert_eq!(turn(&mut second).await?, "one");
        second.send(&support::started(1, "one")?).await?;
        let done = Event::RunCompleted {
            run_id: "one".parse()?,
        };
        second.send(&now_at(2, done)?).await?;
        f.until_sequence(&live.id, 2).await?;

        let fewer = json!({"url": "https://mcp.tracker.example/mcp", "tools": {"allow": ["search"]}, "version": 1});
        let path = "/api/v1/admin/connectors/tracker";
        let (status, body) = call(f, Method::PUT, path, &live.cookie, (Some(fewer), None)).await?;
        assert_eq!(status, 200, "{body}");
        message(f, &live, "two").await?;
        link_ends(&mut second).await?;
        let mut third = f.runtime_of_sandbox(&live.id).await?;
        assert_eq!(names(&third.config), ["docs", "lint", "tracker"]);
        assert_eq!(
            third.config["mcp"][2]["tools"],
            json!({"allow": ["search"]})
        );
        assert_eq!(turn(&mut third).await?, "two");
        Ok(())
    })
    .await
}

// TEST: GW-I-483
/// Changed once more while no runtime is linked: the turn goes to the one that was told the last list.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_a_change_while_it_dials_again_is_told_too(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, SERVERS, async |f| {
        let mut live = live(f).await?;
        patch(f, &live, json!({"mcp_servers": ["docs"]})).await?;
        message(f, &live, "Go on.").await?;
        link_ends(&mut live.runtime).await?;
        patch(f, &live, json!({"mcp_servers": ["lint"]})).await?;
        let mut again = f.runtime_of_sandbox(&live.id).await?;
        assert_eq!(names(&again.config), ["lint"]);
        assert_eq!(turn(&mut again).await?, "Go on.");
        Ok(())
    })
    .await
}

/// The next chunk of an upload, answered as received; a last one is stored under its own name. Its offset, and whether it
/// was the last.
async fn chunk(runtime: &mut Runtime) -> Result<(u64, bool)> {
    let (asked, op) = link::request(runtime).await?;
    let WorkspaceOp::Upload {
        name,
        offset,
        data,
        last,
        ..
    } = op
    else {
        return Err(format!("expected an upload chunk, got {op:?}").into());
    };
    let size = offset
        + base64::engine::general_purpose::STANDARD
            .decode(data)?
            .len() as u64;
    let mut result = json!({"kind": "uploaded", "received": size});
    if last {
        result["file"] = json!({"path": format!("uploads/{name}"), "name": name, "size": size});
    }
    link::reply(runtime, asked, &[result]).await?;
    Ok((offset, last))
}

// TEST: GW-I-483
/// In a microVM an upload goes over the link, a chunk at a time, and between two chunks nothing is asked of it. The change
/// waits for the upload's end: it is stored whole, then the runtime learns its servers, then the message goes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_an_upload_under_way_ends_well_first(pool: PgPool) -> TestResult {
    let config = format!(
        "{SERVERS}[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n",
        "b".repeat(64)
    );
    support::run_configured(pool, None, &config, async |f| {
        let mut live = live(f).await?;
        let (mut body, pieces) =
            futures::channel::mpsc::channel::<std::result::Result<Vec<u8>, std::io::Error>>(4);
        let request = f
            .client
            .post(f.url(&format!("/api/v1/conversations/{}/uploads", live.id)))
            .query(&[("name", "recording.bin")])
            .header("origin", f.origin())
            .header("cookie", &live.cookie)
            .body(reqwest::Body::wrap_stream(pieces));
        let upload = tokio::spawn(request.send());
        // More than one chunk is there, so the first goes; the second waits for the rest of the body.
        body.send(Ok(vec![1; WORKSPACE_CHUNK_BYTES + 1])).await?;
        let (asked, op) = link::request(&mut live.runtime).await?;
        assert!(matches!(op, WorkspaceOp::List { .. }), "{op:?}");
        let none = json!({"kind": "listing", "items": []});
        link::reply(&mut live.runtime, asked, &[none]).await?;
        assert_eq!(chunk(&mut live.runtime).await?, (0, false));

        patch(f, &live, json!({"mcp_servers": ["docs"]})).await?;
        message(f, &live, "Go on.").await?;
        assert!(
            live.runtime.try_action(QUIET).await?.is_none(),
            "something went over the link while the upload stood between two chunks"
        );
        body.send(Ok(vec![2; 10])).await?;
        drop(body);
        assert_eq!(
            chunk(&mut live.runtime).await?,
            (WORKSPACE_CHUNK_BYTES as u64, true)
        );
        assert_eq!(upload.await??.status(), 201, "the upload was cut");

        link_ends(&mut live.runtime).await?;
        let mut again = f.runtime_of_sandbox(&live.id).await?;
        assert_eq!(names(&again.config), ["docs"]);
        assert_eq!(turn(&mut again).await?, "Go on.");
        Ok(())
    })
    .await
}
