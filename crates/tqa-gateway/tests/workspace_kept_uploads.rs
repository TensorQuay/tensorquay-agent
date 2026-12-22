//! ADR-0030's amendment of 6 Dec 2026: a person's files never wait for a sandbox place. GW-I-409: an upload to a
//! microVM workspace with no live sandbox is kept by the gateway at once, with Docker's names and limits, and a message
//! that attaches it is accepted without a sandbox. GW-I-410: kept uploads go into the workspace before the message
//! that follows is delivered, and a name the runtime stored them under is followed. GW-I-411: a files read that must
//! start its task's sandbox while every place is held retires an idle sandbox, and is refused only when none can go.
#[path = "support/fixture.rs"]
mod support;

use std::{collections::BTreeMap, os::unix::fs::PermissionsExt as _};

use base64::Engine as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, runtime::Runtime, workspace_link as link};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame, WorkspaceOp};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Files = BTreeMap<String, Vec<u8>>;

fn firecracker(extra: &str) -> String {
    format!(
        "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n{extra}",
        "b".repeat(64)
    )
}

/// Uploads `body` as `name` and answers the status and the JSON body.
async fn upload(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    name: &str,
    body: reqwest::Body,
) -> Result<(u16, Value)> {
    let response = f
        .client
        .post(f.url(&format!("/api/v1/conversations/{id}/uploads")))
        .query(&[("name", name)])
        .header("origin", f.origin())
        .header("cookie", cookie)
        .body(body)
        .send()
        .await?;
    let status = response.status().as_u16();
    Ok((status, response.json().await.unwrap_or(Value::Null)))
}

async fn message(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    attachments: &[&str],
) -> Result<u16> {
    let accepted = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&uuid::Uuid::now_v7().to_string()),
            &json!({"text": "Use the files", "attachments": attachments}),
        )
        .await?;
    Ok(accepted.status().as_u16())
}

async fn workspace_of(f: &Fixture, id: &ConversationId) -> Result<uuid::Uuid> {
    Ok(
        sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id=$1")
            .bind(uuid::Uuid::parse_str(id.as_str())?)
            .fetch_one(&f.pool)
            .await?,
    )
}

/// The kept uploads of `workspace` on the gateway's storage, by name.
fn kept(f: &Fixture, workspace: uuid::Uuid) -> Result<Files> {
    let directory = f
        .config_storage_root()
        .join("staged")
        .join(workspace.to_string())
        .join("uploads");
    let mut files = Files::new();
    if !directory.exists() {
        return Ok(files);
    }
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "a non-UTF-8 name")?;
        files.insert(name, std::fs::read(entry.path())?);
    }
    Ok(files)
}

fn started(run: &str) -> Result<ServerFrame> {
    Ok(ServerFrame::Event {
        seq: 1.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event: Event::RunStarted {
            run_id: run.parse()?,
        },
    })
}

/// A member's task whose sandbox runs a turn, holding a place that can't be taken.
async fn busy_place(f: &Fixture) -> Result<Runtime> {
    let (other, _) = f.member("busy@example.invalid").await?;
    let busy = f.conversation(other.id).await?;
    let mut runtime = f.runtime(&busy).await?;
    runtime.send(&started("busy")?).await?;
    f.until_sequence(&busy.id, 1).await?;
    Ok(runtime)
}

/// Waits (bounded) for the gateway to start the sandbox of `id`, and connects its runtime.
async fn started_runtime(f: &Fixture, id: &ConversationId) -> Result<Runtime> {
    tokio::time::timeout(support::liveness(), async {
        while f.backend.token(id).is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?;
    f.runtime_for(id).await
}

/// What the runtime received while a message was delivered.
struct Delivery {
    /// Each copied upload: the name it was sent as, and its bytes.
    uploads: Vec<(String, Vec<u8>)>,
    message: ClientFrame,
}

/// Serves the runtime's side of one delivery: an `uploads/` listing answered from `held`, uploads stored under the
/// name `stored` gives (else their own), and the snapshot from `files`; until the user message arrives.
async fn delivery(
    runtime: &mut Runtime,
    held: &[(&str, u64)],
    stored: &BTreeMap<&str, &str>,
    files: &Files,
) -> Result<Delivery> {
    let mut uploads = Vec::new();
    let mut receiving = Vec::new();
    for _ in 0..32 {
        match runtime.action().await? {
            ClientFrame::WorkspaceRequest { request_id, op } => match op {
                WorkspaceOp::List { path, .. } if path == "uploads" => {
                    let items: Vec<Value> = held
                        .iter()
                        .map(|(name, size)| link::item(name, "file", *size))
                        .collect();
                    link::reply(
                        runtime,
                        request_id,
                        &[json!({"kind": "listing", "items": items})],
                    )
                    .await?;
                }
                WorkspaceOp::Upload {
                    name,
                    offset,
                    data,
                    last,
                    ..
                } => {
                    assert_eq!(offset, receiving.len() as u64, "chunks in order");
                    receiving.extend(base64::engine::general_purpose::STANDARD.decode(data)?);
                    let size = receiving.len() as u64;
                    let mut result = json!({"kind": "uploaded", "received": size});
                    if last {
                        let as_name = stored
                            .get(name.as_str())
                            .copied()
                            .unwrap_or(name.as_str())
                            .to_owned();
                        result["file"] = json!({"path": format!("uploads/{as_name}"), "name": as_name, "size": size});
                        uploads.push((name, std::mem::take(&mut receiving)));
                    }
                    link::reply(runtime, request_id, &[result]).await?;
                }
                op => link::answer(runtime, request_id, &op, files).await?,
            },
            message @ ClientFrame::UserMessage { .. } => return Ok(Delivery { uploads, message }),
            ClientFrame::WorkspaceCancel { .. } => {}
            other => return Err(format!("unexpected action {other:?}").into()),
        }
    }
    Err("the message never arrived".into())
}

fn attachments(frame: &ClientFrame) -> Vec<String> {
    match frame {
        ClientFrame::UserMessage { attachments, .. } => attachments.clone(),
        _ => Vec::new(),
    }
}

// TEST: GW-I-409
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_409_an_upload_without_a_live_sandbox_is_kept_at_once(pool: PgPool) -> TestResult {
    let config = firecracker(
        "[files]\nupload_bytes=1024\nuploads_bytes=2048\n[admission]\nslots=1\nper_user=1\n",
    );
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        // Every place is held by another person's running turn.
        let _busy = busy_place(f).await?;
        let conversation = f.conversation(owner.id).await?;
        let id = &conversation.id;
        let workspace = workspace_of(f, id).await?;
        // Kept at once, named as on Docker, never overwriting.
        let first = upload(f, &cookie, id, "My Report.pdf", vec![1_u8; 700].into()).await?;
        assert_eq!(
            first,
            (
                201,
                json!({"path": "uploads/My_Report.pdf", "name": "My_Report.pdf", "size": 700})
            )
        );
        let second = upload(f, &cookie, id, "My Report.pdf", vec![2_u8; 700].into()).await?;
        assert_eq!(second.0, 201);
        assert_eq!(second.1["path"], "uploads/My_Report-2.pdf");
        // Docker's limits: the upload space, and the per-file limit while the body streams.
        let full = upload(f, &cookie, id, "c.bin", vec![0_u8; 700].into()).await?;
        assert_eq!(
            (full.0, &full.1["error"]["code"]),
            (409, &json!("uploads_full"))
        );
        let streamed = reqwest::Body::wrap_stream(futures::stream::iter(
            [vec![0_u8; 700], vec![0_u8; 700]].map(Ok::<_, std::io::Error>),
        ));
        let large = upload(f, &cookie, id, "d.bin", streamed).await?;
        assert_eq!(
            (large.0, &large.1["error"]["code"]),
            (413, &json!("upload_too_large"))
        );
        // A read share cannot upload.
        let (reader, reader_cookie) = f.member("reader@example.invalid").await?;
        let shared = f
            .client
            .put(f.url(&format!(
                "/api/v1/workspaces/{workspace}/shares/{}",
                reader.id
            )))
            .header("origin", f.origin())
            .header("cookie", &cookie)
            .json(&json!({"access": "read"}))
            .send()
            .await?;
        assert_eq!(shared.status(), 200);
        let refused = upload(f, &reader_cookie, id, "e.bin", vec![0_u8; 1].into()).await?;
        assert_eq!(refused.0, 403);
        // Kept privately on the gateway's storage, exactly as received.
        let on_disk = kept(f, workspace)?;
        assert_eq!(
            on_disk,
            Files::from([
                ("My_Report.pdf".to_owned(), vec![1_u8; 700]),
                ("My_Report-2.pdf".to_owned(), vec![2_u8; 700]),
            ])
        );
        let staged = f
            .config_storage_root()
            .join("staged")
            .join(workspace.to_string());
        assert_eq!(std::fs::metadata(&staged)?.permissions().mode() & 0o077, 0);
        // A message attaching them is accepted without a sandbox: it waits for a place like any other.
        let status = message(
            f,
            &cookie,
            id,
            &["uploads/My_Report.pdf", "uploads/My_Report-2.pdf"],
        )
        .await?;
        assert_eq!(status, 202);
        // Nothing was started for any of it.
        assert!(f.backend.created(id).is_none(), "no sandbox was started");
        Ok(())
    })
    .await
}

// TEST: GW-I-410
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_410_kept_uploads_go_in_before_the_message_under_the_name_stored(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &firecracker(""), async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = conversation.id.clone();
        let workspace = workspace_of(f, &id).await?;
        let kept_first = upload(f, &cookie, &id, "data.csv", b"a,b\n".to_vec().into()).await?;
        assert_eq!(kept_first.1["path"], "uploads/data.csv");
        let kept_second = upload(f, &cookie, &id, "notes.txt", b"later\n".to_vec().into()).await?;
        assert_eq!(kept_second.1["path"], "uploads/notes.txt");
        assert_eq!(message(f, &cookie, &id, &["uploads/data.csv"]).await?, 202);
        // The sandbox starts for the message; its kept uploads go in, oldest first, before the message does. The agent
        // made a `data.csv` meanwhile, so the runtime stores the person's file as `data-2.csv`.
        let mut runtime = started_runtime(f, &id).await?;
        let files: Files = [("uploads/data.csv".to_owned(), b"agent's own\n".to_vec())].into();
        let first = delivery(
            &mut runtime,
            &[("data.csv", 12)],
            &BTreeMap::from([("data.csv", "data-2.csv")]),
            &files,
        )
        .await?;
        assert_eq!(
            first.uploads,
            [
                ("data.csv".to_owned(), b"a,b\n".to_vec()),
                ("notes.txt".to_owned(), b"later\n".to_vec())
            ]
        );
        assert_eq!(attachments(&first.message), ["uploads/data-2.csv"]);
        runtime.answer(f, &id, first.message.clone()).await?;
        assert!(kept(f, workspace)?.is_empty(), "nothing stays kept once stored");
        // That message carried the person's upload. A later one naming `data.csv` means the file under that name now
        // (picked from the files, which show both): checked, and delivered, as named.
        let (sent, checked) = tokio::join!(message(f, &cookie, &id, &["uploads/data.csv"]), async {
            let (asked, op) = link::request(&mut runtime).await?;
            assert_eq!(op, WorkspaceOp::Stat { paths: vec!["uploads/data.csv".into()] });
            let stats = json!({"kind": "stats", "items": [{"exists": true, "kind": "file", "size": 4}]});
            link::reply(&mut runtime, asked, &[stats]).await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        });
        checked?;
        assert_eq!(sent?, 202);
        let second = delivery(&mut runtime, &[], &BTreeMap::new(), &files).await?;
        assert!(second.uploads.is_empty(), "nothing more to copy");
        assert_eq!(attachments(&second.message), ["uploads/data.csv"]);
        Ok(())
    })
    .await
}

// TEST: GW-I-410
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_410_a_files_read_copies_kept_uploads_in_first(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &firecracker(""), async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = conversation.id.clone();
        let kept_upload = upload(f, &cookie, &id, "plan.md", b"# Plan\n".to_vec().into()).await?;
        assert_eq!(kept_upload.0, 201);
        // Opening the task's files starts its sandbox; the kept upload goes in before the listing is answered.
        let listing = link::get(
            f,
            &format!("/api/v1/conversations/{id}/files?path=uploads"),
            &cookie,
        );
        let mut runtime = started_runtime(f, &id).await?;
        let (asked, op) = link::request(&mut runtime).await?;
        assert!(
            matches!(op, WorkspaceOp::List { ref path, .. } if path == "uploads"),
            "{op:?}"
        );
        link::reply(
            &mut runtime,
            asked,
            &[json!({"kind": "listing", "items": []})],
        )
        .await?;
        let (asked, op) = link::request(&mut runtime).await?;
        let WorkspaceOp::Upload { name, last, .. } = op else {
            return Err(format!("expected the kept upload, got {op:?}").into());
        };
        assert_eq!((name.as_str(), last), ("plan.md", true));
        // The agent made a `plan.md` meanwhile: the person's is stored as `plan-2.md`.
        let stored = json!({"kind": "uploaded", "received": 7,
            "file": {"path": "uploads/plan-2.md", "name": "plan-2.md", "size": 7}});
        link::reply(&mut runtime, asked, &[stored]).await?;
        let (asked, op) = link::request(&mut runtime).await?;
        assert!(
            matches!(op, WorkspaceOp::List { ref path, .. } if path == "uploads"),
            "{op:?}"
        );
        let items = [
            link::item("plan-2.md", "file", 7),
            link::item("plan.md", "file", 9),
        ];
        link::reply(
            &mut runtime,
            asked,
            &[json!({"kind": "listing", "items": items})],
        )
        .await?;
        let answer = listing.await??;
        assert_eq!(answer.status, 200);
        assert_eq!(answer.json()?["items"][0]["name"], "plan-2.md");
        // The message the person was writing still names the upload as they were told: it gets their file, once.
        let files: Files = [
            ("uploads/plan.md".to_owned(), b"# Agent

".to_vec()),
            ("uploads/plan-2.md".to_owned(), b"# Plan
".to_vec()),
        ]
        .into();
        for (named, delivered) in [("plan-2.md", "uploads/plan-2.md"), ("plan.md", "uploads/plan.md")] {
            let (sent, checked) = tokio::join!(message(f, &cookie, &id, &["uploads/plan.md"]), async {
                let (asked, op) = link::request(&mut runtime).await?;
                assert_eq!(op, WorkspaceOp::Stat { paths: vec![format!("uploads/{named}")] });
                let stats = json!({"kind": "stats", "items": [{"exists": true, "kind": "file", "size": 7}]});
                link::reply(&mut runtime, asked, &[stats]).await?;
                Ok::<_, Box<dyn std::error::Error>>(())
            });
            checked?;
            assert_eq!(sent?, 202);
            let sent = delivery(&mut runtime, &[], &BTreeMap::new(), &files).await?;
            assert_eq!(attachments(&sent.message), [delivered]);
            runtime.answer(f, &id, sent.message.clone()).await?;
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-410
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_410_a_kept_upload_the_workspace_refuses_holds_none_of_the_next_back(
    pool: PgPool,
) -> TestResult {
    let config = firecracker("[files]\nupload_bytes=1024\nuploads_bytes=2048\n");
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = conversation.id.clone();
        let workspace = workspace_of(f, &id).await?;
        for (name, size) in [("a.txt", 100), ("b.bin", 900), ("c.txt", 100)] {
            let (status, _) = upload(f, &cookie, &id, name, vec![b'x'; size].into()).await?;
            assert_eq!(status, 201, "{name} is kept");
        }
        assert_eq!(message(f, &cookie, &id, &["uploads/c.txt"]).await?, 202);
        // Code in the sandbox filled `uploads/` meanwhile (1500 of 2048 bytes): `b.bin` no longer fits, and is refused
        // before any of it goes; `c.txt` still goes in before the message.
        let mut runtime = started_runtime(f, &id).await?;
        let sent = delivery(
            &mut runtime,
            &[("big.bin", 1500)],
            &BTreeMap::new(),
            &Files::new(),
        )
        .await?;
        let copied: Vec<&str> = sent.uploads.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(copied, ["a.txt", "c.txt"]);
        assert_eq!(attachments(&sent.message), ["uploads/c.txt"]);
        let left: Vec<String> = kept(f, workspace)?.into_keys().collect();
        assert_eq!(
            left,
            ["b.bin"],
            "the refused upload stays kept for when there is room"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-411
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_411_a_files_read_retires_nobody_elses_sandbox_for_its_owners_cap(
    pool: PgPool,
) -> TestResult {
    let config = firecracker("[admission]\nslots=3\nper_user=1\n");
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        // The owner's one place runs a turn; another person's finished task idles; a place is free on the host.
        let own = f.conversation(owner.id).await?;
        let mut own_runtime = f.runtime(&own).await?;
        own_runtime.send(&started("own")?).await?;
        f.until_sequence(&own.id, 1).await?;
        let (other, _) = f.member("idle@example.invalid").await?;
        let idle = f.conversation(other.id).await?;
        let _idle_runtime = f.runtime(&idle).await?;
        let next = f.conversation(owner.id).await?;
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_mins(1))
            .build()?;
        let answer = client
            .get(f.url(&format!("/api/v1/conversations/{}/files", next.id)))
            .header("origin", f.origin())
            .header("cookie", &cookie)
            .send()
            .await?;
        assert_eq!(
            answer.status().as_u16(),
            429,
            "only the owner's own place would do"
        );
        // Retiring the other person's sandbox would free a place this read can't use.
        let live: i64 =
            sqlx::query_scalar("SELECT count(*) FROM sandbox_instances WHERE conversation_id=$1")
                .bind(uuid::Uuid::parse_str(idle.id.as_str())?)
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(live, 1, "the other person's idle sandbox stays");
        Ok(())
    })
    .await
}

// TEST: GW-I-411
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_411_a_files_read_retires_an_idle_sandbox_for_its_place(pool: PgPool) -> TestResult {
    let config = firecracker("[admission]\nslots=1\nper_user=1\n");
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        // The only place is held by the person's own finished task, idle.
        let idle = f.conversation(owner.id).await?;
        let _idle_runtime = f.runtime(&idle).await?;
        let next = f.conversation(owner.id).await?;
        let listing = link::get(
            f,
            &format!("/api/v1/conversations/{}/files", next.id),
            &cookie,
        );
        let mut runtime = started_runtime(f, &next.id).await?;
        let (asked, op) = link::request(&mut runtime).await?;
        assert!(matches!(op, WorkspaceOp::List { .. }), "{op:?}");
        link::reply(
            &mut runtime,
            asked,
            &[json!({"kind": "listing", "items": []})],
        )
        .await?;
        assert_eq!(listing.await??.status, 200);
        f.until_released(&idle.id).await
    })
    .await
}

// TEST: GW-I-411
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_411_a_files_read_is_refused_only_when_no_sandbox_can_go(pool: PgPool) -> TestResult {
    let config = firecracker("[admission]\nslots=1\nper_user=1\n");
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let _busy = busy_place(f).await?;
        let next = f.conversation(owner.id).await?;
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_mins(1))
            .build()?;
        let began = std::time::Instant::now();
        let answer = client
            .get(f.url(&format!("/api/v1/conversations/{}/files", next.id)))
            .header("origin", f.origin())
            .header("cookie", &cookie)
            .send()
            .await?;
        let waited = began.elapsed();
        let status = answer.status().as_u16();
        let retry = answer.headers().contains_key("retry-after");
        let body = answer.json::<Value>().await?;
        assert_eq!(
            (status, &body["error"]["code"]),
            (429, &json!("busy")),
            "{body} after {waited:?}"
        );
        assert!(retry, "a refusal says when to ask again");
        // Half the request's bound (`io_timeout`, 10 s here) is spent waiting for a place; the rest is the start's.
        assert!(
            waited >= std::time::Duration::from_secs(5),
            "it waited for a place: {waited:?}"
        );
        assert!(
            waited < std::time::Duration::from_secs(10),
            "refused within the request's bound: {waited:?}"
        );
        assert!(
            f.backend.created(&next.id).is_none(),
            "the busy sandbox kept its place"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-552
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_552_a_message_with_a_file_goes_while_its_runtime_journals(
    pool: PgPool,
) -> TestResult {
    // A short `io_timeout`, so the gateway's own answer comes before the client's bound.
    support::run_configured(pool, None, &firecracker("[limits]\nio_timeout=3\n"), async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = conversation.id.clone();
        // A first message starts the sandbox, and its run goes.
        assert_eq!(message(f, &cookie, &id, &[]).await?, 202);
        let mut runtime = started_runtime(f, &id).await?;
        delivery(&mut runtime, &[], &BTreeMap::new(), &Files::new()).await?;
        let run: tqa_types::RunId = "r-1".parse()?;
        let event = |seq: u64, run_id: Option<tqa_types::RunId>, event| ServerFrame::Event {
            seq: seq.into(),
            run_id,
            step: None,
            ts: "2026-01-01T00:00:00Z".into(),
            event,
        };
        runtime
            .send(&event(
                1,
                None,
                Event::MessageUser {
                    text: "Use the files".into(),
                    attachments: Vec::new(),
                    lead_brief: None,
                    team_wake: None,
                    channel_wake: None,
                    origin: None,
                },
            ))
            .await?;
        runtime
            .send(&event(2, Some(run.clone()), Event::RunStarted { run_id: run.clone() }))
            .await?;
        f.until_sequence(&id, 2).await?;
        // The person sends a message naming a file in the workspace. While the gateway checks the file with the
        // runtime, the run journals its end, as a real run's events go on while the person types.
        let path = format!("/api/v1/conversations/{id}/messages");
        let body = json!({"text": "And this one", "attachments": ["uploads/notes.txt"]});
        let at = std::time::Instant::now();
        let (sent, journaled) = tokio::join!(
            f.action(&path, &cookie, Some("with-a-file"), &body),
            async {
                let (asked, op) = link::request(&mut runtime).await?;
                assert_eq!(op, WorkspaceOp::Stat { paths: vec!["uploads/notes.txt".into()] });
                runtime
                    .send(&event(3, Some(run.clone()), Event::RunCompleted { run_id: run.clone() }))
                    .await?;
                let stats = json!({"kind": "stats", "items": [{"exists": true, "kind": "file", "size": 6}]});
                link::reply(&mut runtime, asked, &[stats]).await?;
                Ok::<_, Box<dyn std::error::Error>>(())
            }
        );
        journaled?;
        let sent = sent?;
        let took = at.elapsed();
        let status = sent.status().as_u16();
        let body = sent.text().await.unwrap_or_default();
        // The message is taken at once, never after the gateway's bound with an error.
        assert_eq!(status, 202, "after {took:?}: {body}");
        assert!(took < std::time::Duration::from_secs(1), "the answer took {took:?}");
        // And the run's end is stored, in order.
        f.until_sequence(&id, 3).await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-552
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_552_a_replayed_key_keeps_its_first_answer_unchecked(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &firecracker(""), async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = conversation.id.clone();
        assert_eq!(message(f, &cookie, &id, &[]).await?, 202);
        let mut runtime = started_runtime(f, &id).await?;
        delivery(&mut runtime, &[], &BTreeMap::new(), &Files::new()).await?;
        let path = format!("/api/v1/conversations/{id}/messages");
        let body = json!({"text": "And this one", "attachments": ["uploads/notes.txt"]});
        let (sent, checked) = tokio::join!(
            f.action(&path, &cookie, Some("with-a-file"), &body),
            async {
                let (asked, op) = link::request(&mut runtime).await?;
                assert_eq!(op, WorkspaceOp::Stat { paths: vec!["uploads/notes.txt".into()] });
                let stats = json!({"kind": "stats", "items": [{"exists": true, "kind": "file", "size": 6}]});
                link::reply(&mut runtime, asked, &[stats]).await?;
                Ok::<_, Box<dyn std::error::Error>>(())
            }
        );
        checked?;
        let sent = sent?;
        assert_eq!(sent.status(), 202);
        let first = sent.bytes().await?;
        // Sent again with the same key: the first answer, and the file isn't asked about again.
        let again = f.action(&path, &cookie, Some("with-a-file"), &body).await?;
        assert_eq!(again.status(), 202);
        assert_eq!(again.bytes().await?, first);
        while let Some(action) = runtime.try_action(std::time::Duration::from_millis(300)).await? {
            assert!(
                !matches!(action, ClientFrame::WorkspaceRequest { op: WorkspaceOp::Stat { .. }, .. }),
                "asked again: {action:?}"
            );
        }
        Ok(())
    })
    .await
}
