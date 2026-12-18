//! TOOL-U-167: `list_tasks` and `send_to_task` against a fake gateway: their specs, what each sends (the call's own
//! idempotency key with every send), what the model sees, and the gateway's refusals in words.
use super::{TaskClient, tools};
use crate::{
    PreparedAction, Tool, ToolContext, ToolError, ToolName, builtin::channel::ChannelFailure,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, PoisonError};
use tokio_util::sync::CancellationToken;
use tqa_types::{TaskList, TaskMessage, TaskMessageSent, TaskRef, TaskSummary};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const CHAT: &str = "0193f000-0000-7000-8000-000000000001";
const SALES: &str = "0193f000-0000-7000-8000-000000000002";

/// What the fake saw, one line per call, and how it answers.
#[derive(Default)]
struct Fake {
    seen: Mutex<Vec<String>>,
    failure: Option<(&'static str, &'static str)>,
    details: Option<Value>,
    retry_after: Option<u64>,
    empty: bool,
}

impl Fake {
    fn note(&self, line: String) -> Result<(), ChannelFailure> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
        match self.failure {
            Some((code, message)) => Err(ChannelFailure::new(code, message)
                .with_details(self.details.clone())
                .with_retry_after(self.retry_after)),
            None => Ok(()),
        }
    }
    fn seen(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn summary(
    id: &str,
    title: &str,
    running: bool,
    this_task: bool,
) -> Result<TaskSummary, Box<dyn std::error::Error>> {
    Ok(TaskSummary {
        id: id.parse()?,
        title: title.into(),
        environment: "desktop".into(),
        running,
        last_active_at: "2026-12-13T00:10:00Z".into(),
        this_task,
    })
}

#[async_trait]
impl TaskClient for Fake {
    async fn list(
        &self,
        title: Option<&str>,
        _cancel: &CancellationToken,
    ) -> Result<TaskList, ChannelFailure> {
        self.note(format!("list title={title:?}"))?;
        if self.empty {
            return Ok(TaskList { tasks: Vec::new() });
        }
        let tasks = [
            summary(CHAT, "Shop chat", true, true),
            summary(SALES, "Sales quotes", false, false),
        ]
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ChannelFailure::new("gateway_error", "fixture"))?;
        Ok(TaskList { tasks })
    }
    async fn send(
        &self,
        task: &str,
        message: &TaskMessage,
        key: &str,
        _cancel: &CancellationToken,
    ) -> Result<TaskMessageSent, ChannelFailure> {
        self.note(format!(
            "send {task} {:?} {:?} key={key}",
            message.text, message.attachments
        ))?;
        Ok(TaskMessageSent {
            task: TaskRef {
                id: task
                    .parse()
                    .map_err(|_| ChannelFailure::new("not_found", "no such task"))?,
                title: "Sales quotes".into(),
            },
        })
    }
}

fn context() -> Result<(tempfile::TempDir, ToolContext), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let clock = tqa_testkit::FakeClock::new();
    let cx = ToolContext {
        workspace: crate::WorkspaceRoot::open(directory.path())?,
        cancel: CancellationToken::new(),
        clock: Arc::new(clock.clone()),
        sleeper: Arc::new(tqa_testkit::FakeSleeper::new(clock)),
        env_allow: vec![],
        limits: crate::ToolLimits::RECOMMENDED,
        memory: None,
    };
    Ok((directory, cx))
}

fn prepared(tool: &dyn Tool, args: Value) -> Result<PreparedAction, Box<dyn std::error::Error>> {
    let permission = serde_json::from_value(
        json!({"conversation_id":"c-1","run_id":"r-1","step":1,"attempt":1,"call_id":"call-7"}),
    )?;
    Ok(PreparedAction::new(
        tool.spec().name.clone(),
        args,
        permission,
    )?)
}

fn tool(fake: &Arc<Fake>, name: &'static str) -> Result<Arc<dyn Tool>, Box<dyn std::error::Error>> {
    let found = tools(fake.clone())
        .into_iter()
        .find(|tool| tool.spec().name == ToolName::builtin(name));
    Ok(found.ok_or(format!("no {name}"))?)
}

fn text(output: &crate::ToolOutput) -> String {
    output.text.clone()
}

// TEST: TOOL-U-167
#[test]
fn tool_u_167_the_specs_say_by_id_never_by_title() -> TestResult {
    let fake = Arc::new(Fake::default());
    let names: Vec<String> = tools(fake.clone())
        .iter()
        .map(|tool| tool.spec().name.as_str().to_owned())
        .collect();
    assert_eq!(names, vec!["list_tasks", "send_to_task"]);
    let list = tool(&fake, "list_tasks")?;
    let send = tool(&fake, "send_to_task")?;
    assert_eq!(list.spec().parameters["required"], json!(["title"]));
    assert_eq!(
        list.spec().parameters["properties"]["title"]["type"],
        json!(["string", "null"])
    );
    assert_eq!(
        send.spec().parameters["required"],
        json!(["task_id", "text", "attachments"])
    );
    assert_eq!(
        send.spec().parameters["properties"]["attachments"]["maxItems"],
        json!(32)
    );
    for said in [
        "another of the person's tasks",
        "id",
        "never its title",
        "uploads/",
    ] {
        assert!(
            send.spec().description.contains(said),
            "{said:?} in {:?}",
            send.spec().description
        );
    }
    assert!(
        list.spec().description.contains("send_to_task"),
        "{}",
        list.spec().description
    );
    assert!(list.spec().parallel_safe && !send.spec().parallel_safe);
    Ok(())
}

// TEST: TOOL-U-167
#[tokio::test]
async fn tool_u_167_list_tasks_shows_each_id_and_marks_this_task() -> TestResult {
    let fake = Arc::new(Fake::default());
    let (_directory, cx) = context()?;
    let list = tool(&fake, "list_tasks")?;
    let shown = text(&list.call(json!({"title": "sales"}), &cx).await?);
    assert_eq!(fake.seen(), vec!["list title=Some(\"sales\")"]);
    for said in [
        format!(
            "{CHAT}: \"Shop chat\" (desktop), running, last active 2026-12-13T00:10:00Z (this task)"
        ),
        format!("{SALES}: \"Sales quotes\" (desktop), idle, last active 2026-12-13T00:10:00Z"),
        "send_to_task".to_owned(),
    ] {
        assert!(shown.contains(&said), "{said:?} in {shown}");
    }
    // A blank or null-word title is no filter.
    let _ = list.call(json!({"title": "None"}), &cx).await?;
    let _ = list.call(json!({"title": null}), &cx).await?;
    assert_eq!(fake.seen()[1..], ["list title=None", "list title=None"]);

    let none = Arc::new(Fake {
        empty: true,
        ..Fake::default()
    });
    let shown = text(
        &tool(&none, "list_tasks")?
            .call(json!({"title": "zebra"}), &cx)
            .await?,
    );
    assert!(
        shown.contains("No task") && shown.contains("zebra"),
        "{shown}"
    );
    Ok(())
}

// TEST: TOOL-U-167
#[tokio::test]
async fn tool_u_167_send_to_task_sends_by_id_with_the_call_s_own_key() -> TestResult {
    let fake = Arc::new(Fake::default());
    let (_directory, cx) = context()?;
    let send = tool(&fake, "send_to_task")?;
    let args = json!({"task_id": SALES, "text": "A quote for 3 oak chairs?", "attachments": ["uploads/chair.jpg"]});
    let shown = text(
        &send
            .call_prepared(prepared(send.as_ref(), args)?, &cx)
            .await?,
    );
    assert_eq!(
        fake.seen(),
        vec![format!(
            "send {SALES} \"A quote for 3 oak chairs?\" [\"uploads/chair.jpg\"] key=r-1:call-7"
        )]
    );
    assert!(
        shown.contains(&format!("Sent to task \"Sales quotes\" ({SALES})")),
        "{shown}"
    );
    // No attachments is an empty list, null included.
    let args = json!({"task_id": SALES, "text": "Thanks", "attachments": null});
    let _ = send
        .call_prepared(prepared(send.as_ref(), args)?, &cx)
        .await?;
    assert!(
        fake.seen()[1].contains("[] key=r-1:call-7"),
        "{:?}",
        fake.seen()
    );
    Ok(())
}

// TEST: TOOL-U-167
#[tokio::test]
async fn tool_u_167_a_refusal_is_said_in_words_with_its_code() -> TestResult {
    let (_directory, cx) = context()?;
    for (code, said) in [
        (
            "not_found",
            "no such task of yours: list_tasks shows your tasks' ids",
        ),
        ("own_task", "this is your own task"),
        (
            "hop_limit",
            "at most 3 messages in a row without the person",
        ),
        (
            "task_messages_limit",
            "this task (yours, not the one you wrote to) has sent its messages",
        ),
    ] {
        let fake = Arc::new(Fake {
            failure: Some((code, "gateway words")),
            ..Fake::default()
        });
        let send = tool(&fake, "send_to_task")?;
        let args = json!({"task_id": SALES, "text": "Hello", "attachments": []});
        let failed = send
            .call_prepared(prepared(send.as_ref(), args)?, &cx)
            .await;
        let Err(ToolError::Channel {
            code: got,
            detail: message,
        }) = failed
        else {
            return Err(format!("expected a failure for {code}, got {failed:?}").into());
        };
        assert_eq!(got, code);
        assert!(message.contains(said), "{said:?} in {message:?}");
    }
    // A task id is checked before anything is sent.
    let fake = Arc::new(Fake::default());
    let send = tool(&fake, "send_to_task")?;
    let args = json!({"task_id": "Sales quotes", "text": "Hello", "attachments": []});
    assert!(
        send.call_prepared(prepared(send.as_ref(), args)?, &cx)
            .await
            .is_err()
    );
    assert!(fake.seen().is_empty(), "{:?}", fake.seen());
    Ok(())
}

// TEST: TOOL-U-170
/// A send past the task's hourly number of task messages is refused `429 task_messages_limit` with `Retry-After`; the
/// agent is told when it may send again, in minutes rounded up, and that nothing was sent. Without a `Retry-After` it is
/// told to try later.
#[tokio::test]
async fn tool_u_170_the_hourly_limit_says_when_sending_works_again() -> TestResult {
    let (_directory, cx) = context()?;
    for (retry_after, expected) in [
        (Some(1500), "try again in about 25 minutes"),
        (Some(1501), "try again in about 26 minutes"),
        (Some(20), "try again in about 1 minute"),
        (None, "try again later"),
    ] {
        let fake = Arc::new(Fake {
            failure: Some((
                "task_messages_limit",
                "the task has sent its task messages for this hour",
            )),
            retry_after,
            ..Fake::default()
        });
        let send = tool(&fake, "send_to_task")?;
        let args = json!({"task_id": SALES, "text": "Hello"});
        let failed = send
            .call_prepared(prepared(send.as_ref(), args)?, &cx)
            .await;
        let Err(ToolError::Channel { code, detail }) = failed else {
            return Err(format!("expected a refusal, got {failed:?}").into());
        };
        assert_eq!(code, "task_messages_limit");
        assert!(detail.contains(expected), "{retry_after:?}: {detail:?}");
        assert!(detail.contains("nothing was sent"), "{detail:?}");
    }
    Ok(())
}

// TEST: TOOL-U-169
/// A file the message names that isn't in the workspace is refused `not_found` naming it in `details.path` (GW-I-422);
/// the agent is told that file is missing and nothing was sent, never "no such task of yours" (SBX-F-043 EDGE-ATT on
/// cand1850a, 14 Dec 2026: the task it had just listed was said not to exist and the file went unnamed).
#[tokio::test]
async fn tool_u_169_a_missing_file_is_named_not_taken_for_a_missing_task() -> TestResult {
    let (_directory, cx) = context()?;
    let fake = Arc::new(Fake {
        failure: Some(("not_found", "notes/missing.txt: record not found")),
        details: Some(json!({"path": "notes/missing.txt"})),
        ..Fake::default()
    });
    let send = tool(&fake, "send_to_task")?;
    let args = json!({"task_id": SALES, "text": "Hello", "attachments": ["notes/missing.txt"]});
    let failed = send
        .call_prepared(prepared(send.as_ref(), args)?, &cx)
        .await;
    let Err(ToolError::Channel { code, detail }) = failed else {
        return Err(format!("expected a refusal, got {failed:?}").into());
    };
    assert_eq!(code, "not_found");
    assert!(detail.contains("notes/missing.txt"), "{detail:?}");
    assert!(detail.contains("nothing was sent"), "{detail:?}");
    assert!(!detail.contains("no such task"), "{detail:?}");
    assert!(!detail.contains("record not found"), "{detail:?}");
    Ok(())
}

// TEST: TOOL-U-168
/// `send_to_task` takes a file's path as the other file tools do, absolute in the workspace or relative to it, and
/// sends it relative (ADR-0042, the real-model check of 13 Dec 2026: `/workspace/uploads/table.png` was refused with a
/// bare "invalid request"); a path outside the workspace is refused naming it, before anything is sent. Its answer
/// tells the agent to end its turn to wait for the reply, never to guess it (the same check: the chat task answered
/// its customer at once with a price it made up).
#[tokio::test]
async fn tool_u_168_send_to_task_takes_workspace_paths_and_says_how_to_wait() -> TestResult {
    let fake = Arc::new(Fake::default());
    let (_directory, cx) = context()?;
    let send = tool(&fake, "send_to_task")?;
    let root = cx.workspace.path().to_owned();
    std::fs::create_dir(root.join("uploads"))?;
    let absolute = root.join("uploads/table.png").display().to_string();
    let args = json!({"task_id": SALES, "text": "A quote?", "attachments": [absolute, "./uploads/a.txt", "uploads//b.txt"]});
    let shown = text(
        &send
            .call_prepared(prepared(send.as_ref(), args)?, &cx)
            .await?,
    );
    assert_eq!(
        fake.seen(),
        vec![format!(
            "send {SALES} \"A quote?\" [\"uploads/table.png\", \"uploads/a.txt\", \"uploads/b.txt\"] key=r-1:call-7"
        )]
    );
    for said in ["end your turn", "wait"] {
        assert!(shown.contains(said), "{said:?} in {shown}");
    }
    for outside in ["/etc/passwd", "../outside.txt"] {
        let args = json!({"task_id": SALES, "text": "A quote?", "attachments": ["uploads/a.txt", outside]});
        let refused = send
            .call_prepared(prepared(send.as_ref(), args)?, &cx)
            .await;
        let Err(ToolError::InvalidArgs { path, detail }) = refused else {
            return Err(format!("{outside} was sent: {refused:?}").into());
        };
        assert_eq!(path, "attachments");
        assert!(
            detail.contains(outside) && detail.contains("inside the workspace"),
            "{detail}"
        );
    }
    assert_eq!(fake.seen().len(), 1, "nothing sent with a path outside");
    Ok(())
}
