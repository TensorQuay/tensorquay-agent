//! RT-I-079: a watcher started while a run is going leaves the run whole (ADR-0042). On the real stack (WEB-E2E-160,
//! 13 Dec 2026) the agent's shell call started a watcher; its `watcher.started` notice took the run's next sequence,
//! the run's next event found a gap, and the runtime stopped ("runtime history is not contiguous"), its sandbox and
//! the watcher with it. Here the run's shell call sleeps while a watcher is started through `tqa-watch`'s socket: the
//! run must go on to its next step and complete, its frames contiguous, the notice journaled too, and the watcher still
//! running. Real processes, a fake gateway. (A notice journaled just before a run starts is drained into the history
//! that run is given; that race isn't made to happen here.)
//! RT-I-105: a lead that watches reads, in the very run that started the watcher, that a helper on its files waits.
#[path = "support/fixture.rs"]
mod support;
use std::time::Duration;
use support::{Fixture, TestResult, answer, stop, user};
use tqa_runtime::watch_protocol::{Reply, Request, request};
use tqa_testkit::{Script, Scripted};
use tqa_types::{Event, ServerFrame};

fn shell(command: &str) -> Script {
    Script::new(vec![Scripted::ToolCall {
        name: "shell".into(),
        arguments_json: serde_json::json!({ "command": command }).to_string(),
        split_into: 1,
    }])
}

/// Asks the runtime on `name`, waiting for it to listen.
async fn ask(name: &str, asked: Request) -> Result<Reply, Box<dyn std::error::Error>> {
    for _ in 0..100 {
        let (name, asked) = (name.to_owned(), asked.clone());
        if let Ok(reply) = tokio::task::spawn_blocking(move || request(&name, &asked)).await? {
            // The fake gateway counts a registration when the link opens, a moment before the runtime applies the
            // session; until then a start is refused as off (RT-I-081).
            if !reply
                .error
                .as_deref()
                .is_some_and(|why| why.starts_with("watchers are off"))
            {
                return Ok(reply);
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("the watcher socket never answered".into())
}

/// The stored events' names in order, with their sequences.
fn journaled(f: &Fixture) -> Vec<(tqa_types::Seq, String)> {
    f.gateway
        .stored()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event { seq, event, .. } => Some((*seq, support::event_name(event))),
            _ => None,
        })
        .collect()
}

/// Waits for event `name`; a timeout names it, with what was journaled and how the runtime ended if it did.
async fn reached(
    f: &Fixture,
    name: &str,
    task: &tokio::task::JoinHandle<Result<(), tqa_runtime::RuntimeError>>,
) -> TestResult {
    f.wait_event(name).await.map_err(|_| {
        format!(
            "no {name}; runtime finished: {}; journaled: {:?}",
            task.is_finished(),
            journaled(f)
        )
        .into()
    })
}

// TEST: RT-I-079
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_079_a_watcher_started_during_a_run_leaves_the_run_whole() -> TestResult {
    let f = Fixture::new(vec![shell("sleep 2; echo slept"), answer()]).await?;
    f.gateway.set_bound(true);
    let name = format!("tqa-watch-rt-i-079-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    reached(&f, "tool.start", &task).await?;
    // While the shell call sleeps, as the agent's own `tqa-watch` call would from inside it.
    let started = ask(
        &name,
        Request::Start {
            command: "n=0; while :; do n=$((n + 1)); echo $n > beat; sleep 0.1; done".into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    reached(&f, "run.completed", &task).await?;
    let names = journaled(&f);
    assert!(
        !names.iter().any(|(_, name)| name == "run.failed"),
        "{names:?}"
    );
    let seqs: Vec<tqa_types::Seq> = names.iter().map(|(seq, _)| *seq).collect();
    assert!(
        seqs.windows(2).all(|pair| pair[0].next() == Some(pair[1])),
        "contiguous: {names:?}"
    );
    let results: Vec<String> = f
        .gateway
        .stored()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::ToolResult { content, .. },
                ..
            } => Some(content.clone()),
            _ => None,
        })
        .collect();
    assert!(
        results
            .first()
            .is_some_and(|result| result.contains("slept")),
        "{results:?}"
    );
    reached(&f, "watcher.started", &task).await?;
    // The runtime is still up and the watcher still beats.
    let beat = f.directory.path().join("workspace").join("beat");
    let first = std::fs::read_to_string(&beat).unwrap_or_default();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_ne!(
        std::fs::read_to_string(&beat).unwrap_or_default(),
        first,
        "the watcher still runs"
    );
    assert!(!task.is_finished(), "the runtime is still running");
    stop(shutdown, task).await
}

fn tool(name: &str, arguments: &serde_json::Value) -> Script {
    Script::new(vec![Scripted::ToolCall {
        name: name.into(),
        arguments_json: arguments.to_string(),
        split_into: 1,
    }])
}

/// The tool results journaled so far.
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

/// The gateway's answers to a lead's start of a helper on `workspace`, and to its reads.
fn answers(f: &Fixture, workspace: &str) {
    f.gateway.set_team_answers(
        serde_json::json!({"member": {"name": "editor", "workspace": workspace}, "seq": 1, "lead_tools": true}),
        serde_json::json!({"messages": [], "last_seq": 1, "more": false,
                           "hint": {"kind": "yield_files", "member": "editor"}}),
    );
}

/// Waits, ten seconds at most, until `count` tool results are journaled.
async fn answered(f: &Fixture, count: usize) {
    for _ in 0..200 {
        if results(f).len() >= count {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// TEST: RT-I-105
// F193: a watching task keeps its files past its turn's end (GW-I-606), so a helper on them waited unnoticed. The gateway
// can't say so in time: it hears of a watcher that starts or stops in a run only at that run's end (RT-I-079).
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_105_a_lead_reads_in_the_same_run_that_its_watcher_keeps_a_helper_waiting()
-> TestResult {
    let until = |file: &str| shell(&format!("while [ ! -e {file} ]; do sleep 0.1; done"));
    let start = serde_json::json!({"role": "editor", "workspace": "my_files",
        "brief": {"objective": "o", "output": "p", "boundaries": "b"}});
    let read = serde_json::json!({ "wait": 20 });
    let f = Fixture::new(vec![
        until("watching"),
        tool("start_member", &start),
        tool("read_reports", &read),
        until("copy"),
        tool("start_member", &start),
        until("stopped"),
        tool("read_reports", &read),
        answer(),
    ])
    .await?;
    f.gateway.set_team_role(Some("lead"));
    answers(&f, "my_files");
    f.gateway.set_bound(true);
    let name = format!("tqa-watch-rt-i-105-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    let workspace = f.directory.path().join("workspace");
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    reached(&f, "tool.start", &task).await?;
    let command = "sleep 600".into();
    let started = ask(&name, Request::Start { command }).await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    std::fs::write(workspace.join("watching"), "")?;
    // The start's answer and the first wait's are in; then a helper with its own copy, and the lead stops its watcher.
    answered(&f, 3).await;
    answers(&f, "own_copy");
    std::fs::write(workspace.join("copy"), "")?;
    answered(&f, 5).await;
    let stopped = ask(&name, Request::Stop { id: "w1".into() }).await?;
    assert_eq!(stopped.error, None, "{stopped:?}");
    std::fs::write(workspace.join("stopped"), "")?;
    reached(&f, "run.completed", &task).await?;
    let said = results(&f);
    assert_eq!(said.len(), 7, "{said:?}");
    let waits = "Helper editor can't start while your watcher w1 runs";
    assert!(
        said[1].starts_with("Started helper editor") && said[1].contains(waits),
        "{said:?}"
    );
    assert!(said[2].contains(waits), "{said:?}");
    // A helper with its own copy waits for nobody.
    assert!(
        said[4].starts_with("Started helper editor") && !said[4].contains("can't start"),
        "{said:?}"
    );
    // It stopped the watcher: its turn's end is enough now.
    assert!(!said[6].contains(waits), "{said:?}");
    assert!(said[6].contains("end your turn now so it can"), "{said:?}");
    // All that before the gateway heard of the watcher.
    let names = journaled(&f);
    let place = |wanted: &str| names.iter().position(|(_, name)| name == wanted);
    reached(&f, "watcher.ended", &task).await?;
    assert!(
        place("watcher.started").is_none_or(|heard| Some(heard) > place("run.completed")),
        "{names:?}"
    );
    stop(shutdown, task).await
}
