//! One workspace that Kim shares with two colleagues (GW-I-461): Kim's price list, the three people's tasks on it, the
//! ways Kim takes Lee's share back, and what Lee's task may still do afterwards.
#![allow(
    dead_code,
    reason = "each of the two test files uses its own share of these"
)]
use crate::support::{self, DEADLINE, Fixture, TestResult, runtime::Runtime};
use reqwest::Method;
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
pub const QUIET: Duration = Duration::from_secs(1);
/// A sandbox on files its person may no longer change ends within this time of the change, and its page is told.
pub const ENDS: Duration = Duration::from_secs(5);
/// What the gateway answers a message, and gives as the task's `cannot_run`, when the person may no longer edit the
/// workspace.
pub const CODE: &str = "workspace_edit_required";
pub const LEE: &str = "lee@example.invalid";
pub const PRICES: &str = "oak table 900 EUR\n";

/// A person, signed in.
pub struct Person {
    pub id: Uuid,
    pub cookie: String,
}

async fn person(f: &Fixture, email: &str) -> Result<Person> {
    let (user, cookie) = f.member(email).await?;
    Ok(Person {
        id: user.id,
        cookie,
    })
}

/// How Kim takes back what Lee could do.
#[derive(Clone, Copy, Debug)]
pub enum Change {
    Removed,
    /// "Can edit" lowered to "Can view" on the person's row.
    View,
    /// The same, by sharing with the email again.
    ViewByEmail,
}

/// Kim's workspace with a price list, shared for writing with Lee and Sam, and a task of each on it.
pub struct World {
    pub kim: Person,
    pub lee: Person,
    pub sam: Person,
    pub workspace: String,
    pub kims: ConversationId,
    pub lees: ConversationId,
    pub sams: ConversationId,
    /// The workspace's folder on the host (Docker; a microVM's files are an image the gateway never reads).
    pub folder: PathBuf,
}

/// An API call as `cookie`'s person, with a key of its own.
pub async fn api(
    f: &Fixture,
    cookie: &str,
    (method, path): (Method, &str),
    body: Option<Value>,
) -> Result<(u16, Value)> {
    let key = Uuid::now_v7().to_string();
    support::call(f, method, path, cookie, (body, Some(&key))).await
}

/// What is wrong with the reason that `person`'s task gives for not running: `wanted`, or none for a task that may run.
/// It is read from the task, so that it's still there after the page is loaded again.
pub async fn reason(
    f: &Fixture,
    (person, id): (&Person, &ConversationId),
    wanted: Option<&str>,
) -> Result<Option<String>> {
    let path = format!("/api/v1/conversations/{id}");
    let (status, task) = api(f, &person.cookie, (Method::GET, &path), None).await?;
    let given = &task["cannot_run"];
    Ok((status != 200 || given.as_str() != wanted)
        .then(|| format!("the task's reason: {status} {given}, not {wanted:?}")))
}

pub async fn world(f: &Fixture) -> Result<World> {
    f.admin().await?;
    let kim = person(f, "kim@example.invalid").await?;
    let lee = person(f, LEE).await?;
    let sam = person(f, "sam@example.invalid").await?;
    let body = Some(json!({"name": "Shop"}));
    let (status, made) = api(f, &kim.cookie, (Method::POST, "/api/v1/workspaces"), body).await?;
    assert_eq!(status, 201, "{made}");
    let workspace = made["id"].as_str().ok_or("workspace")?.to_owned();
    for colleague in [&lee, &sam] {
        share(f, (&kim, colleague), &workspace, "write").await?;
    }
    let kims = task(f, &kim, &workspace).await?;
    let lees = task(f, &lee, &workspace).await?;
    let sams = task(f, &sam, &workspace).await?;
    let folder = f.config_storage_root().join("workspaces").join(&workspace);
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("prices.txt"), PRICES)?;
    Ok(World {
        kim,
        lee,
        sam,
        workspace,
        kims,
        lees,
        sams,
        folder,
    })
}

async fn share(
    f: &Fixture,
    (owner, with): (&Person, &Person),
    workspace: &str,
    access: &str,
) -> TestResult {
    let path = format!("/api/v1/workspaces/{workspace}/shares/{}", with.id);
    let body = Some(json!({"access": access}));
    let (status, answer) = api(f, &owner.cookie, (Method::PUT, &path), body).await?;
    assert_eq!(status, 200, "{answer}");
    Ok(())
}

/// A new task of `who`'s on `workspace`.
pub async fn task(f: &Fixture, who: &Person, workspace: &str) -> Result<ConversationId> {
    let body = json!({"title": "Prices", "model_route": "local", "workspace_id": workspace});
    let path = (Method::POST, "/api/v1/conversations");
    let (status, made) = api(f, &who.cookie, path, Some(body)).await?;
    assert_eq!(status, 201, "{made}");
    Ok(made["id"].as_str().ok_or("task")?.parse()?)
}

impl World {
    /// Kim takes Lee's share back; when, just before asking for it.
    pub async fn take_back(&self, f: &Fixture, change: Change) -> Result<Instant> {
        let shares = format!("/api/v1/workspaces/{}/shares", self.workspace);
        let person = format!("{shares}/{}", self.lee.id);
        let (method, path, body, done) = match change {
            Change::Removed => (Method::DELETE, person, None, 204),
            Change::View => (Method::PUT, person, Some(json!({"access": "read"})), 200),
            Change::ViewByEmail => {
                let body = json!({"email": LEE, "access": "read"});
                (Method::PUT, shares, Some(body), 200)
            }
        };
        let when = Instant::now();
        let (status, answer) = api(f, &self.kim.cookie, (method, &path), body).await?;
        assert_eq!(status, done, "{change:?}: {answer}");
        Ok(when)
    }

    /// Kim shares it with Lee for writing (again).
    pub async fn share_again(&self, f: &Fixture) -> TestResult {
        share(f, (&self.kim, &self.lee), &self.workspace, "write").await
    }

    /// Lee's share goes as a release before 18.5.1 took it back: the row only.
    pub async fn taken_back_by_an_earlier_release(&self, f: &Fixture) -> TestResult {
        let gone = sqlx::query(
            "DELETE FROM workspace_shares WHERE workspace_id = $1::uuid AND user_id = $2",
        )
        .bind(&self.workspace)
        .bind(self.lee.id)
        .execute(&f.pool)
        .await?;
        assert_eq!(gone.rows_affected(), 1);
        Ok(())
    }

    /// The names in the shared files' `uploads/`, sorted.
    pub fn uploads(&self) -> Vec<String> {
        names(&self.folder.join("uploads"))
    }
}

/// The names in a folder, sorted; none when it isn't there.
pub fn names(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

pub fn lifecycle(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

/// Starts `run` at `seq` in the task, as its runtime reports it.
pub async fn start_run(
    f: &Fixture,
    (id, runtime): (&ConversationId, &mut Runtime),
    (seq, run): (u64, &str),
) -> TestResult {
    let run_id: tqa_types::RunId = run.parse()?;
    let mut started = lifecycle(
        seq,
        Event::RunStarted {
            run_id: run_id.clone(),
        },
    );
    if let ServerFrame::Event { run_id: of, .. } = &mut started {
        *of = Some(run_id);
    }
    runtime.send(&started).await?;
    f.until_sequence(id, seq).await
}

/// Ends `run` at `seq`, as its runtime would if it still has its link: one whose sandbox ended has none.
pub async fn end_run(runtime: &mut Runtime, (seq, run): (u64, &str)) -> TestResult {
    let run_id = run.parse()?;
    let _ended_already = runtime
        .send(&lifecycle(seq, Event::RunCompleted { run_id }))
        .await;
    Ok(())
}

/// The turn the runtime must be given: it may take up to [`DEADLINE`] under load, and how long it took is printed, so
/// that a real delay of the gateway shows. A cancel isn't one; the end of its link is none.
#[allow(
    clippy::print_stderr,
    reason = "how long an expected turn took shows in the test's output"
)]
pub async fn expected_turn(runtime: &mut Runtime) -> Option<String> {
    let started = Instant::now();
    loop {
        let left = DEADLINE.saturating_sub(started.elapsed());
        if left.is_zero() {
            eprintln!("expected turn: none within {DEADLINE:?}");
            return None;
        }
        match runtime.try_action(left).await {
            Ok(Some(ClientFrame::UserMessage { text, .. })) => {
                eprintln!("expected turn after {:?}", started.elapsed());
                return Some(text);
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                eprintln!("expected turn: none after {:?}", started.elapsed());
                return None;
            }
        }
    }
}

/// A turn the runtime is given soon, if any: for "none comes", which waits [`QUIET`] only. A cancel isn't one, nor is
/// the end of its link.
pub async fn next_turn(runtime: &mut Runtime) -> Option<String> {
    loop {
        match runtime.try_action(QUIET).await {
            Ok(Some(ClientFrame::UserMessage { text, .. })) => return Some(text),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return None,
        }
    }
}

/// Whether the task has a sandbox now.
pub async fn has_sandbox(f: &Fixture, id: &ConversationId) -> Result<bool> {
    Ok(f.backend.list_conversations().await?.contains(id))
}

/// Whether the task's sandbox is gone within [`ENDS`] of `when`.
pub async fn sandbox_ends(f: &Fixture, id: &ConversationId, when: Instant) -> Result<bool> {
    while has_sandbox(f, id).await? {
        if when.elapsed() >= ENDS {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(true)
}

/// Passes of the admission queue, so a turn that may start does.
pub async fn passes(f: &Fixture) -> TestResult {
    for _ in 0..10 {
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// Waits, with passes of the queue, until the task has a sandbox; whether it got one within the deadline.
pub async fn gets_sandbox(f: &Fixture, id: &ConversationId) -> Result<bool> {
    let started = Instant::now();
    while !has_sandbox(f, id).await? {
        if started.elapsed() >= DEADLINE {
            return Ok(false);
        }
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(true)
}

/// The person's message to the task: the status and the answer.
pub async fn say(
    f: &Fixture,
    who: &Person,
    id: &ConversationId,
    (text, attachments): (&str, &[&str]),
) -> Result<(u16, Value)> {
    let path = format!("/api/v1/conversations/{id}/messages");
    let body = json!({"text": text, "attachments": attachments});
    api(f, &who.cookie, (Method::POST, &path), Some(body)).await
}

/// [`say`] without attachments, accepted.
pub async fn message(f: &Fixture, who: &Person, id: &ConversationId, text: &str) -> TestResult {
    let (status, answer) = say(f, who, id, (text, &[])).await?;
    assert_eq!(status, 202, "{answer}");
    Ok(())
}

/// How many turns whose key starts with `prefix` the gateway stored for the task, sent or not.
pub async fn turns(f: &Fixture, id: &ConversationId, prefix: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1::uuid AND starts_with(key, $2) \
         AND queued_frame IS NOT NULL",
    )
    .bind(id.as_str())
    .bind(prefix)
    .fetch_one(&f.pool)
    .await?)
}

/// How many of the task's turns still wait to go out.
pub async fn waiting(f: &Fixture, id: &ConversationId) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1::uuid \
         AND execution_status IN ('queued', 'sending')",
    )
    .bind(id.as_str())
    .fetch_one(&f.pool)
    .await?)
}

pub fn creates(f: &Fixture) -> usize {
    f.backend.creates.load(Ordering::SeqCst)
}

/// A runtime route called as the task whose sandbox holds `token`.
pub async fn as_task(
    f: &Fixture,
    token: &SecretString,
    (method, path): (Method, &str),
    body: Option<Value>,
) -> Result<(u16, Value)> {
    let mut request = f
        .client
        .request(method, f.url(path))
        .bearer_auth(token.expose_secret())
        .header("idempotency-key", Uuid::now_v7().to_string())
        .header("x-tqa-run-id", "run-1");
    if let Some(body) = body {
        request = request.json(&body);
    }
    support::send_retrying(request).await
}

/// What a share taken back must leave behind in Lee's task: no sandbox, no turn that waits, and none delivered to
/// `runtime` meanwhile.
pub async fn still_runs(
    f: &Fixture,
    id: &ConversationId,
    runtime: Option<&mut Runtime>,
) -> Result<Vec<String>> {
    let mut wrong = Vec::new();
    if let Some(runtime) = runtime
        && let Some(text) = next_turn(runtime).await
    {
        wrong.push(format!("a turn went out to Lee's task: {text}"));
    }
    passes(f).await?;
    if has_sandbox(f, id).await? {
        wrong.push("Lee's task has a sandbox on the files".into());
    }
    let left = waiting(f, id).await?;
    if left > 0 {
        wrong.push(format!("{left} turns of Lee's task still wait"));
    }
    Ok(wrong)
}

pub fn none_went_on(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "after Kim took the share back: {wrong:#?}"
    );
}
