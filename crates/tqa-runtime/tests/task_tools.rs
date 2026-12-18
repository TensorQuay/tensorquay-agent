//! RT-I-078: tasks message each other (ADR-0042 section 9). Every run from a gateway at revision 17 or later gets
//! `list_tasks` and `send_to_task`, unless the profile's allow-list leaves them out; an older gateway's run gets
//! neither. A send reaches `POST /runtime/tasks/{id}/messages` with the runtime token, the tool call's own idempotency
//! key and the message; a list reaches `GET /runtime/tasks`; the model reads the gateway's answer.
#[path = "support/fixture.rs"]
mod support;
use serde_json::{Value, json};
use support::*;
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, Event, ServerFrame};

const TASK_TOOLS: [&str; 2] = ["list_tasks", "send_to_task"];
const SALES: &str = "0193f000-0000-7000-8000-000000000002";

fn call(name: &str, arguments: &Value) -> Script {
    Script::new(vec![Scripted::ToolCall {
        name: name.into(),
        arguments_json: arguments.to_string(),
        split_into: 1,
    }])
}

/// The session from a gateway at `revision`, with `profile` when given.
fn set_session(f: &Fixture, revision: Option<u16>, profile: Option<Value>) -> TestResult {
    let mut session = serde_json::to_value(session()?)?;
    if let Some(revision) = revision {
        session["gateway_revision"] = json!(revision);
    }
    if let Some(profile) = profile {
        session["profile"] = profile;
    }
    f.gateway
        .set_session(ClientFrame::parse(&serde_json::to_vec(&session)?)?)?;
    Ok(())
}

fn tasks() -> Vec<Value> {
    vec![
        json!({"id": SALES, "title": "Sales quotes", "environment": "minimal", "running": false,
                "last_active_at": "2026-12-13T00:10:00Z"}),
    ]
}

/// Runs one message and answers the task tools the model was offered.
async fn offered(f: &Fixture) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    stop(shutdown, task).await?;
    let body: Value = f
        .gateway
        .model_requests()
        .into_iter()
        .next()
        .ok_or("no model request")?
        .body;
    Ok(body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
        .filter(|name| TASK_TOOLS.contains(&name.as_str()))
        .collect())
}

fn results(f: &Fixture) -> Vec<String> {
    f.gateway
        .stored()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::ToolResult { content, .. },
                ..
            } => Some(content.clone()),
            _ => None,
        })
        .collect()
}

// TEST: RT-I-078
#[tokio::test]
async fn rt_i_078_a_run_from_a_revision_17_gateway_gets_the_two_tools() -> TestResult {
    let f = Fixture::in_memory(vec![answer()]).await?;
    f.gateway.set_tasks(Some(tasks()));
    set_session(&f, Some(17), None)?;
    assert_eq!(offered(&f).await?, TASK_TOOLS);
    // An older gateway has no task routes: neither tool.
    for revision in [None, Some(16)] {
        let f = Fixture::in_memory(vec![answer()]).await?;
        set_session(&f, revision, None)?;
        assert!(offered(&f).await?.is_empty(), "{revision:?}");
    }
    // A profile's allow-list decides, tool by tool.
    for (allowed, expected) in [
        (json!(["read_file"]), Vec::<&str>::new()),
        (json!(["read_file", "list_tasks"]), vec!["list_tasks"]),
    ] {
        let f = Fixture::in_memory(vec![answer()]).await?;
        set_session(
            &f,
            Some(17),
            Some(json!({"name": "reader", "tools": allowed})),
        )?;
        assert_eq!(offered(&f).await?, expected, "{allowed}");
    }
    Ok(())
}

// TEST: RT-I-078
#[tokio::test]
async fn rt_i_078_a_send_reaches_the_gateway_with_the_call_s_own_key() -> TestResult {
    let send = json!({"task_id": SALES, "text": "A quote for 3 oak chairs?", "attachments": null});
    let f = Fixture::in_memory(vec![
        call("list_tasks", &json!({"title": "sales"})),
        call("send_to_task", &send),
        answer(),
    ])
    .await?;
    f.gateway.set_tasks(Some(tasks()));
    set_session(&f, Some(17), None)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    stop(shutdown, task).await?;
    let listed = f
        .gateway
        .requests()
        .into_iter()
        .filter(|request| request.path == "/runtime/tasks")
        .collect::<Vec<_>>();
    assert!(
        !listed.is_empty() && listed.iter().all(|request| request.authenticated),
        "{listed:?}"
    );
    let sends = f.gateway.task_sends();
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert_eq!(sends[0].task, SALES);
    assert!(sends[0].authenticated);
    assert_eq!(
        sends[0].body,
        json!({"text": "A quote for 3 oak chairs?", "attachments": []})
    );
    let key = sends[0].key.as_deref().ok_or("no idempotency key")?;
    assert!(key.contains(':') || key.starts_with("h:"), "{key}");
    let shown = results(&f);
    assert!(
        shown
            .iter()
            .any(|result| result.contains(SALES) && result.contains("Sales quotes")),
        "the list: {shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|result| result.contains(&format!("Sent to task \"Sales quotes\" ({SALES})"))),
        "the send: {shown:?}"
    );
    Ok(())
}

// TEST: RT-I-082
/// A send past the task's hourly number of task messages: the gateway answers `429 task_messages_limit` with
/// `Retry-After`, and the model reads when it may send again, not only that it can't.
#[tokio::test]
async fn rt_i_082_the_hourly_limit_s_wait_reaches_the_model() -> TestResult {
    let send = json!({"task_id": SALES, "text": "A quote for 3 oak chairs?"});
    let f = Fixture::in_memory(vec![call("send_to_task", &send), answer()]).await?;
    f.gateway.set_tasks(Some(tasks()));
    f.gateway.set_task_messages_limit(Some(1500));
    set_session(&f, Some(17), None)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    stop(shutdown, task).await?;
    assert_eq!(f.gateway.task_sends().len(), 1, "sent once, never retried");
    let shown = results(&f);
    assert!(
        shown
            .iter()
            .any(|result| result.contains("task_messages_limit")
                && result.contains("try again in about 25 minutes")),
        "{shown:?}"
    );
    Ok(())
}
