//! GW-I-660: what a page asks by itself (`if_awake=true`: a run's changes, one file's diff, a folder's list, a preview's
//! pass) starts no sandbox on a microVM installation, and answers as the same request without it while one is live and on
//! Docker. An open page had started an old task's sandbox again and again (found on 27 Dec 2026).
//! GW-I-675: neither does a file of an open preview, which the previewed page's own script may ask for without end.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{collections::BTreeMap, sync::atomic::Ordering};
use support::{Fixture, TestResult, runtime::Runtime, workspace_link as link};
use tqa_types::{ClientFrame, ConversationId, Event, RunId, ServerFrame, WorkspaceOp};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Files = BTreeMap<String, Vec<u8>>;

fn microvm() -> String {
    format!(
        "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n[admission]\nslots=1\nper_user=1\n",
        "b".repeat(64)
    )
}

fn files(text: &str) -> Files {
    BTreeMap::from([("notes.txt".to_owned(), text.as_bytes().to_vec())])
}

/// What a page asks by itself, `word` saying whether it says so.
fn asks(id: &ConversationId, word: bool) -> [(Method, String, Option<Value>); 4] {
    let task = format!("/api/v1/conversations/{id}");
    let (first, next) = if word {
        ("?if_awake=true", "&if_awake=true")
    } else {
        ("", "")
    };
    let mut pass = json!({"folder": ""});
    if word {
        pass["if_awake"] = json!(true);
    }
    [
        (Method::GET, format!("{task}/runs/r-1/changes{first}"), None),
        (
            Method::GET,
            format!("{task}/runs/r-1/changes/diff?path=notes.txt{next}"),
            None,
        ),
        (Method::GET, format!("{task}/files{first}"), None),
        (Method::POST, format!("{task}/site"), Some(pass)),
    ]
}

/// The request sent, its status and body once it is answered.
fn ask(
    f: &Fixture,
    cookie: &str,
    (method, path, body): (Method, String, Option<Value>),
) -> tokio::task::JoinHandle<reqwest::Result<(u16, Value)>> {
    let mut request = f
        .client
        .request(method, f.url(&path))
        .header("origin", f.origin())
        .header("cookie", cookie);
    if let Some(body) = body {
        request = request.json(&body);
    }
    tokio::spawn(async move {
        let answer = request.send().await?;
        let status = answer.status().as_u16();
        // A refused query is said in plain text.
        Ok((
            status,
            serde_json::from_slice(&answer.bytes().await?).unwrap_or_default(),
        ))
    })
}

/// The answer without what is new each time: a pass's own secret.
fn plain((status, mut body): (u16, Value)) -> (u16, Value) {
    for field in ["pass", "url"] {
        if let Some(value) = body.get_mut(field) {
            *value = json!("");
        }
    }
    (status, body)
}

/// One run that turned `notes.txt` from "one" into two lines, reported from start to end.
async fn ran(f: &Fixture, cookie: &str, id: &ConversationId, runtime: &mut Runtime) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&uuid::Uuid::now_v7().to_string()),
            &json!({"text": "Write it", "attachments": []}),
        )
        .await?;
    assert_eq!(sent.status(), 202);
    loop {
        match runtime.action().await? {
            ClientFrame::WorkspaceRequest { request_id, op } => {
                link::answer(runtime, request_id, &op, &files("one\n")).await?;
            }
            ClientFrame::UserMessage { .. } => break,
            _ => {}
        }
    }
    let run: RunId = "r-1".parse()?;
    let events = [
        Event::RunStarted {
            run_id: run.clone(),
        },
        Event::RunCompleted {
            run_id: run.clone(),
        },
    ];
    for (seq, event) in (1_u64..).zip(events) {
        let frame = ServerFrame::Event {
            seq: seq.into(),
            run_id: Some(run.clone()),
            step: None,
            ts: "2026-01-01T00:00:00Z".into(),
            event,
        };
        runtime.send(&frame).await?;
    }
    f.until_sequence(id, 2).await
}

/// Waits for `answer`, the runtime meanwhile serving every read of the workspace.
async fn served(
    runtime: &mut Runtime,
    mut answer: tokio::task::JoinHandle<reqwest::Result<(u16, Value)>>,
) -> Result<(u16, Value)> {
    let now = files("one\ntwo\n");
    loop {
        tokio::select! {
            done = &mut answer => return Ok(plain(done??)),
            asked = link::request(runtime) => {
                let (request, op) = asked?;
                if matches!(op, WorkspaceOp::List { .. }) {
                    let empty = json!({"kind": "listing", "items": []});
                    link::reply(runtime, request, &[empty]).await?;
                } else {
                    link::answer(runtime, request, &op, &now).await?;
                }
            }
        }
    }
}

// TEST: GW-I-660
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_660_what_a_page_asks_by_itself_starts_no_sandbox(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &microvm(), async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let id = task.id.clone();
        let mut runtime = f.runtime(&task).await?;
        ran(f, &cookie, &id, &mut runtime).await?;

        // Awake: with and without the word the same answers.
        for (word, without) in asks(&id, true).into_iter().zip(asks(&id, false)) {
            let path = word.1.clone();
            let quiet = served(&mut runtime, ask(f, &cookie, word)).await?;
            let loud = served(&mut runtime, ask(f, &cookie, without)).await?;
            assert!((200..=201).contains(&quiet.0), "{path}: {quiet:?}");
            assert_eq!(quiet, loud, "{path}");
        }

        // At rest: nothing starts, and nothing is ended to make room.
        let stop = format!("/api/v1/admin/sandboxes/{id}/stop");
        let key = uuid::Uuid::now_v7().to_string();
        let stopped = f.action(&stop, &cookie, Some(&key), &json!({})).await?;
        assert_eq!(stopped.status(), 202);
        f.until_released(&id).await?;
        let ended = f.backend.destroys.load(Ordering::SeqCst);
        for word in asks(&id, true) {
            let path = word.1.clone();
            let (status, body) = ask(f, &cookie, word).await??;
            assert_eq!(
                (status, &body["error"]["code"]),
                (409, &json!("sandbox_not_ready")),
                "{path}"
            );
        }
        f.gateway.sandboxes().admission_pass_now().await?;
        let count = "SELECT count(*) FROM sandbox_instances";
        let held: i64 = sqlx::query_scalar(count).fetch_one(&f.pool).await?;
        assert_eq!(held, 0, "a page's own question took a place");
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), ended);

        // The control: a person's press, the same without the word, starts it and is answered.
        let [changes, ..] = asks(&id, false);
        let pressed = ask(f, &cookie, changes);
        tokio::time::timeout(support::liveness(), async {
            while f.backend.live_token(&id).await?.is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            Ok::<_, tqa_sandbox::SandboxError>(())
        })
        .await??;
        let mut runtime = f.runtime_of_sandbox(&id).await?;
        let (status, body) = served(&mut runtime, pressed).await?;
        assert_eq!(
            (status, &body["files"][0]["path"]),
            (200, &json!("notes.txt"))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-660
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_660_on_docker_the_word_changes_nothing(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "", async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        for (word, without) in asks(&task.id, true).into_iter().zip(asks(&task.id, false)) {
            let path = word.1.clone();
            let quiet = plain(ask(f, &cookie, word).await??);
            assert_eq!(quiet, plain(ask(f, &cookie, without).await??), "{path}");
        }
        // Neither true nor false is refused, as for every other value the gateway doesn't know.
        let odd = format!("/api/v1/conversations/{}/files?if_awake=maybe", task.id);
        assert_eq!(ask(f, &cookie, (Method::GET, odd, None)).await??.0, 400);
        Ok(())
    })
    .await
}

// TEST: GW-I-738
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_738_a_parameter_the_changes_dont_know_is_passed_over(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "", async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let changes = format!("/api/v1/conversations/{}/runs/r-1/changes", task.id);
        let plainly = ask(f, &cookie, (Method::GET, changes.clone(), None)).await??;
        assert_ne!(plainly.0, 400, "{plainly:?}");
        // What a program or a proxy adds to an address: the route took any of it until 18.6.5.
        for more in ["_=1767000000", "utm_source=mail", "if_awake=true&_=1"] {
            let path = format!("{changes}?{more}");
            let answer = ask(f, &cookie, (Method::GET, path, None)).await??;
            assert_eq!(plain(answer), plain(plainly.clone()), "{more}");
        }
        // The word itself is still read, never guessed.
        let odd = format!("{changes}?if_awake=maybe&_=1");
        assert_eq!(ask(f, &cookie, (Method::GET, odd, None)).await??.0, 400);
        Ok(())
    })
    .await
}

/// Whether a sandbox of the task's was started before `answer` came, and the answer if none was.
async fn unstarted(
    f: &Fixture,
    id: &ConversationId,
    mut answer: tokio::task::JoinHandle<reqwest::Result<(u16, Value)>>,
) -> Result<Option<(u16, Value)>> {
    tokio::time::timeout(support::liveness(), async {
        loop {
            tokio::select! {
                done = &mut answer => return Ok(Some(done??)),
                () = tokio::time::sleep(std::time::Duration::from_millis(20)) => {
                    if f.backend.live_token(id).await?.is_some() {
                        return Ok(None);
                    }
                }
            }
        }
    })
    .await?
}

/// Waits for the answer to a site's file, the runtime meanwhile serving `text` for every read.
async fn site_file(
    runtime: &mut Runtime,
    text: &Value,
    mut answer: tokio::task::JoinHandle<reqwest::Result<(u16, Value)>>,
) -> Result<(u16, Value)> {
    use base64::Engine as _;
    let bytes = serde_json::to_vec(text)?;
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    loop {
        tokio::select! {
            done = &mut answer => return Ok(done??),
            asked = link::request(runtime) => {
                let (request, op) = asked?;
                let part = if matches!(op, WorkspaceOp::List { .. }) {
                    json!({"kind": "listing", "items": []})
                } else {
                    link::content(&data, bytes.len() as u64, true)
                };
                link::reply(runtime, request, &[part]).await?;
            }
        }
    }
}

// TEST: GW-I-675
/// A dashboard left open asks for its own data every few seconds. Its files come while the sandbox is there; at rest
/// each is refused at once, and only a new pass that a person's press asks for starts the sandbox.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_675_an_open_previews_own_files_start_no_sandbox(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &microvm(), async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let id = task.id.clone();
        let mut runtime = f.runtime(&task).await?;
        let site = format!("/api/v1/conversations/{id}/site");
        let mint = || (Method::POST, site.clone(), Some(json!({"folder": ""})));
        let sales = json!({"sales": 1});
        let (status, pass) = site_file(&mut runtime, &sales, ask(f, &cookie, mint())).await?;
        assert_eq!(status, 201, "{pass}");
        let root = pass["url"].as_str().ok_or("no address")?.to_owned();
        let data = |root: &str| (Method::GET, format!("{root}data.json"), None);

        // Awake: the page's file, as ever.
        let shown = site_file(&mut runtime, &sales, ask(f, "", data(&root))).await?;
        assert_eq!(shown, (200, sales.clone()));

        // At rest: the page's script asks again and again, and for its own page too.
        let stop = format!("/api/v1/admin/sandboxes/{id}/stop");
        let key = uuid::Uuid::now_v7().to_string();
        let stopped = f.action(&stop, &cookie, Some(&key), &json!({})).await?;
        assert_eq!(stopped.status(), 202);
        f.until_released(&id).await?;
        let page = (Method::GET, root.clone(), None);
        for asked in [data(&root), data(&root), page] {
            let path = asked.1.clone();
            let (status, body) = unstarted(f, &id, ask(f, "", asked))
                .await?
                .ok_or_else(|| format!("{path} started the task's sandbox"))?;
            assert_eq!(
                (status, &body["error"]["code"]),
                (409, &json!("sandbox_not_ready")),
                "{path}"
            );
        }
        f.gateway.sandboxes().admission_pass_now().await?;
        let count = "SELECT count(*) FROM sandbox_instances";
        let held: i64 = sqlx::query_scalar(count).fetch_one(&f.pool).await?;
        assert_eq!(held, 0, "a preview's own file took a place");

        // The control: a new pass, as a person's Reload asks for it, starts the sandbox, and the files are there again.
        let pressed = ask(f, &cookie, mint());
        tokio::time::timeout(support::liveness(), async {
            while f.backend.live_token(&id).await?.is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            Ok::<_, tqa_sandbox::SandboxError>(())
        })
        .await??;
        let mut runtime = f.runtime_of_sandbox(&id).await?;
        let (status, pass) = site_file(&mut runtime, &sales, pressed).await?;
        assert_eq!(status, 201, "{pass}");
        let root = pass["url"].as_str().ok_or("no address")?.to_owned();
        let shown = site_file(&mut runtime, &sales, ask(f, "", data(&root))).await?;
        assert_eq!(shown, (200, sales));
        Ok(())
    })
    .await
}
