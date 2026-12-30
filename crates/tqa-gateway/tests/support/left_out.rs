//! What the tests of a left-out part share (ADR-0048): a task with answered turns, and the calls of its route.
#![allow(dead_code)] // Each integration target compiles this shared harness on its own.
use crate::support::{Fixture, TestResult, runtime::Runtime};
use reqwest::Method;
use serde_json::{Value, json};
use tqa_types::{ConversationId, ServerFrame};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub async fn send(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    // A key has no spaces.
    let key = text.replace(|letter: char| !letter.is_ascii_alphanumeric(), "-");
    let sent = f
        .action(&path, cookie, Some(&key), &json!({"text": text}))
        .await?;
    assert_eq!(sent.status(), 202, "{text}");
    Ok(())
}

/// The next turn the runtime is given, which it answers with a whole short run; its text and what it says is left out.
pub async fn given(
    f: &Fixture,
    runtime: &mut Runtime,
    id: &ConversationId,
) -> Result<(String, Option<Value>)> {
    let frame = serde_json::to_value(runtime.answered(f, id).await?)?;
    assert_eq!(frame["type"], "user.message", "{frame}");
    let text = frame["text"].as_str().ok_or("text")?.to_owned();
    Ok((text, frame.get("left_out").cloned()))
}

/// One answered turn for each text: its message, its run's start and its end, so three events each.
pub async fn turns(
    f: &Fixture,
    runtime: &mut Runtime,
    cookie: &str,
    id: &ConversationId,
    texts: &[&str],
) -> TestResult {
    for text in texts {
        send(f, cookie, id, text).await?;
        assert_eq!(given(f, runtime, id).await?.0, *text);
    }
    Ok(())
}

/// A task with three answered turns, at 1 to 3, 4 to 6 and 7 to 9.
pub async fn three_turns(f: &Fixture) -> Result<(String, ConversationId, Runtime)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&task).await?;
    turns(f, &mut runtime, &cookie, &task.id, &["one", "two", "three"]).await?;
    Ok((cookie, task.id, runtime))
}

/// An event of the task, as its runtime journals it.
pub fn event(seq: u64, event: &Value) -> Result<ServerFrame> {
    Ok(serde_json::from_value(json!({
        "type":"event","seq":seq,"run_id":event["run_id"],"step":null,"ts":"2026-01-01T00:00:00Z","event":event
    }))?)
}

/// The choice as the gateway keeps it with the task: null for one that never had any.
pub async fn kept(f: &Fixture, id: &ConversationId) -> Result<Value> {
    let kept: Option<Value> = sqlx::query_scalar("SELECT left_out FROM conversations WHERE id=$1")
        .bind(Uuid::parse_str(id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
    Ok(kept.unwrap_or(Value::Null))
}

pub fn part(from: u64, through: u64) -> Value {
    json!({"from": from, "through": through})
}

/// What a page has seen when its person chooses: the last event, and what is left out by then.
#[derive(Clone)]
pub struct Seen {
    pub last_seq: u64,
    pub left_out: Value,
}
impl Seen {
    pub fn new(last_seq: u64) -> Self {
        Self::with(last_seq, json!([]))
    }
    pub fn with(last_seq: u64, left_out: Value) -> Self {
        Self { last_seq, left_out }
    }
}

/// The two routes that change what is left out: `PUT` chooses a point, `POST` brings back.
pub fn route(id: &ConversationId, method: &Method) -> String {
    let choice = format!("/api/v1/conversations/{id}/history/left-out");
    if *method == Method::POST {
        format!("{choice}/bring-back")
    } else {
        choice
    }
}

async fn asked(
    f: &Fixture,
    cookie: &str,
    method: Method,
    id: &ConversationId,
    body: Value,
) -> Result<(u16, Value)> {
    let path = route(id, &method);
    crate::support::call(f, method, &path, cookie, (Some(body), None)).await
}

/// Goes on from before the message at `from`: it and all after it are left out.
pub async fn leave_out(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    from: u64,
    seen: &Seen,
) -> Result<(u16, Value)> {
    let body = json!({"from": from, "last_seq": seen.last_seq, "left_out": seen.left_out});
    asked(f, cookie, Method::PUT, id, body).await
}

/// Brings back the part that begins at `from`, or everything.
pub async fn bring_back(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    from: Option<u64>,
    seen: &Seen,
) -> Result<(u16, Value)> {
    let mut body = json!({"last_seq": seen.last_seq, "left_out": seen.left_out});
    if let Some(from) = from {
        body["from"] = json!(from);
    }
    asked(f, cookie, Method::POST, id, body).await
}

/// An answer's status and its error's code.
pub fn refusal(answer: &(u16, Value)) -> (u16, &str) {
    (
        answer.0,
        answer.1["error"]["code"].as_str().unwrap_or_default(),
    )
}
