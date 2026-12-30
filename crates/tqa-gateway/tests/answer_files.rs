//! What the gateway gives a page for the files an answer shows (ADR-0030): the state of a shared workspace's file, whoever
//! changed it (GW-I-655), and an answer's own words, the same bytes for a program as in every release before (GW-I-656).
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;

use base64::Engine as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::{Duration, SystemTime};
use support::{Fixture, TestResult, workspace_link as link};
use tqa_types::{ClientFrame, ConversationId, ServerFrame, WorkspaceOp};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const FIRST: &[u8] = b"\x89PNG\r\n\x1a\nsales to March";
const AGAIN: &[u8] = b"\x89PNG\r\n\x1a\nsales to May";

/// The page's own read of the picture, which wakes nothing.
fn quiet(id: &ConversationId, which: &str) -> String {
    format!("/api/v1/conversations/{id}/files/{which}?path=chart.png&if_awake=true")
}

/// The picture's version and time, as the task's page is told.
async fn state(f: &Fixture, id: &ConversationId, cookie: &str) -> Result<(Value, String)> {
    let answer = link::get(f, &quiet(id, "content"), cookie).await??;
    assert_eq!(answer.status, 200);
    let file = answer.json()?;
    let time = file["modified_at"].as_str().ok_or("modified_at")?;
    Ok((file["etag"].clone(), time.to_owned()))
}

// TEST: GW-I-655
/// Two people's tasks on one workspace, on Docker: the picture drawn again for one of them is another version, and newer,
/// for the other too, so the first answer's page can say that it changed.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_655_a_file_another_task_draws_again_is_newer_for_both(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let world = shared_files::world(f).await?;
        let path = world.folder.join("chart.png");
        std::fs::write(&path, FIRST)?;
        let hour_ago = SystemTime::now() - Duration::from_hours(1);
        std::fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(hour_ago)?;
        let before = state(f, &world.kims, &world.kim.cookie).await?;
        std::fs::write(&path, AGAIN)?;
        let after = state(f, &world.kims, &world.kim.cookie).await?;
        assert_ne!(before.0, after.0, "another version");
        assert!(before.1 < after.1, "newer: {} then {}", before.1, after.1);
        assert_eq!(after, state(f, &world.lees, &world.lee.cookie).await?);
        let bytes = link::get(f, &quiet(&world.kims, "download"), &world.kim.cookie).await??;
        assert_eq!((bytes.status, bytes.body.as_slice()), (200, AGAIN));
        Ok(())
    })
    .await
}

// TEST: GW-I-655
/// On a microVM the sandbox that has the workspace answers for each of its tasks: the first person's sleeping task reads
/// the file as the other's running one has it, and no sandbox is started for it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_655_a_sleeping_task_reads_through_the_one_awake(pool: PgPool) -> TestResult {
    let microvm = format!(
        "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n",
        "b".repeat(64)
    );
    support::run_configured(pool, None, &microvm, async |f| {
        let world = shared_files::world(f).await?;
        let asleep = link::get(f, &quiet(&world.kims, "content"), &world.kim.cookie).await??;
        assert_eq!(asleep.status, 409, "the control: nobody's sandbox is awake");
        let mut runtime = f.runtime_for(&world.lees).await?;
        let asked = link::get(f, &quiet(&world.kims, "content"), &world.kim.cookie);
        loop {
            let ClientFrame::WorkspaceRequest { request_id, op } = runtime.action().await? else {
                continue;
            };
            let read = matches!(op, WorkspaceOp::Read { .. });
            let answer = if read {
                let data = base64::engine::general_purpose::STANDARD.encode(AGAIN);
                link::content(&data, AGAIN.len() as u64, true)
            } else {
                json!({"kind": "listing", "items": []})
            };
            link::reply(&mut runtime, request_id, &[answer]).await?;
            if read {
                break;
            }
        }
        let shown = asked.await??;
        assert_eq!(shown.status, 200);
        assert_eq!(shown.json()?["size"], AGAIN.len());
        assert!(f.backend.created(&world.kims).is_none(), "one was started");
        Ok(())
    })
    .await
}

/// A run whose answer names a picture, a report and a picture elsewhere, as 18.6.4 gives it to a program.
const ANSWER: [&str; 6] = [
    r#"{"type":"event","seq":1,"run_id":"r-1","step":null,"ts":"2026-12-27T00:00:00Z","event":{"type":"run.started","run_id":"r-1"}}"#,
    r#"{"type":"event","seq":2,"run_id":"r-1","step":1,"ts":"2026-12-27T00:00:01Z","event":{"type":"text.delta","text":"March was the weakest month.\n\n![Sales by mo"}}"#,
    r#"{"type":"event","seq":3,"run_id":"r-1","step":1,"ts":"2026-12-27T00:00:02Z","event":{"type":"text.delta","text":"nth](chart.png)\n\n- [Report](<my report.pdf>)\n"}}"#,
    r#"{"type":"event","seq":4,"run_id":"r-1","step":1,"ts":"2026-12-27T00:00:03Z","event":{"type":"text.delta","text":"- ![图表](/workspace/图%20表.png)\n"}}"#,
    r#"{"type":"event","seq":5,"run_id":"r-1","step":1,"ts":"2026-12-27T00:00:04Z","event":{"type":"text.delta","text":"\n![x](https://example.invalid/pixel.png)"}}"#,
    r#"{"type":"event","seq":6,"run_id":"r-1","step":null,"ts":"2026-12-27T00:00:05Z","event":{"type":"run.completed","run_id":"r-1"}}"#,
];

// TEST: GW-I-656
/// A program that reads a task gets an answer that shows files as before: its history and its stream, byte for byte.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_656_an_answers_files_change_nothing_for_a_program(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        for said in ANSWER {
            let frame = ServerFrame::parse(said.as_bytes())?;
            f.gateway.events().append(&id, frame).await?;
        }
        let base = format!("/api/v1/conversations/{id}/events");
        let history = f.get(&format!("{base}?after=0&limit=100"), &cookie).await?;
        let history = history.text().await?;
        // The same words; the history gives an object's fields in alphabetical order, as this value does.
        let items: Vec<Value> = ANSWER
            .iter()
            .map(|said| serde_json::from_str(said))
            .collect::<std::result::Result<_, _>>()?;
        let items = format!(r#""items":{}"#, Value::Array(items));
        assert!(history.contains(&items), "{history}\nnot\n{items}");

        let mut stream = f
            .get(&format!("{base}?stream=1&protocol=1&after=0"), &cookie)
            .await?;
        let mut told = Vec::new();
        while !String::from_utf8_lossy(&told).contains(ANSWER[5]) {
            let chunk = tokio::time::timeout(support::liveness(), stream.chunk()).await??;
            told.extend_from_slice(&chunk.ok_or("the stream ended")?);
        }
        let told = String::from_utf8(told)?;
        let durable: Vec<&str> = told
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(str::trim_start)
            .filter(|data| data.starts_with(r#"{"type":"event""#))
            .collect();
        assert_eq!(durable, ANSWER);
        Ok(())
    })
    .await
}
