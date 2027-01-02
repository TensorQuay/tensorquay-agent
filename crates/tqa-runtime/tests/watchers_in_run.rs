//! RT-I-079: a watcher started while a run is going leaves the run whole (ADR-0042). On the real stack (WEB-E2E-160,
//! 13 Dec 2026) the agent's shell call started a watcher; its `watcher.started` notice took the run's next sequence,
//! the run's next event found a gap, and the runtime stopped ("runtime history is not contiguous"), its sandbox and
//! the watcher with it. Here the run's shell call sleeps while a watcher is started through `tqa-watch`'s socket: the
//! run must go on to its next step and complete, its frames contiguous, the notice journaled too, and the watcher still
//! running. Real processes, a fake gateway. (A notice journaled just before a run starts is drained into the history
//! that run is given; that race isn't made to happen here.)
//! RT-I-129: the run itself says, in its own sequence, that a watcher started or was stopped in it (27 Dec 2026: an
//! environment lost during that run took the watcher with it, and nobody could tell the agent).
//! RT-I-134: a run that reaches its time limit ends alone: the watcher lives, and the next run has its full time.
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
// doesn't say so: the runtime, which runs the watcher, does.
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
    reached(&f, "watcher.ended", &task).await?;
    stop(shutdown, task).await
}

/// Every stored event's sequence follows the last one's.
fn whole(names: &[(tqa_types::Seq, String)]) {
    assert!(
        names
            .windows(2)
            .all(|pair| pair[0].0.next() == Some(pair[1].0)),
        "contiguous: {names:?}"
    );
}

/// Where each event named `wanted` stands.
fn places(names: &[(tqa_types::Seq, String)], wanted: &str) -> Vec<usize> {
    (0..names.len())
        .filter(|at| names[*at].1 == wanted)
        .collect()
}

/// A runtime whose run is in its first call, which waits for the file `watching`, with a watcher started meanwhile.
async fn watching_in_a_run(
    scripts: Vec<Script>,
    name: &str,
) -> Result<(Fixture, support::RuntimeTask), Box<dyn std::error::Error>> {
    let f = Fixture::new(scripts).await?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.to_owned());
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    reached(&f, "tool.start", &task).await?;
    let command = "sleep 600".into();
    let started = ask(name, Request::Start { command }).await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    Ok((f, (shutdown, task)))
}

// TEST: RT-I-129
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_129_a_run_says_itself_that_a_watcher_started_and_was_stopped_in_it() -> TestResult {
    let until = |file: &str| shell(&format!("while [ ! -e {file} ]; do sleep 0.1; done"));
    let name = format!("tqa-watch-rt-i-129-{}", std::process::id());
    let scripts = vec![until("watching"), until("stopped"), until("go"), answer()];
    let (f, (shutdown, task)) = watching_in_a_run(scripts, &name).await?;
    let workspace = f.directory.path().join("workspace");
    std::fs::write(workspace.join("watching"), "")?;
    // The run's second call waits for a file that isn't there: whatever comes now comes during the run.
    reached(&f, "watcher.started", &task).await?;
    let names = journaled(&f);
    let at = places(&names, "watcher.started");
    assert_eq!(at.len(), 1, "{names:?}");
    assert_eq!(names[at[0] - 1].1, "tool.result", "{names:?}");
    // It is the run's own frame.
    assert!(
        f.gateway.stored().iter().any(|frame| matches!(
            frame,
            ServerFrame::Event {
                run_id: Some(_),
                event: Event::WatcherStarted { watcher, command },
                ..
            } if watcher == "w1" && command == "sleep 600"
        )),
        "{names:?}"
    );
    let stopped = ask(&name, Request::Stop { id: "w1".into() }).await?;
    assert_eq!(stopped.error, None, "{stopped:?}");
    std::fs::write(workspace.join("stopped"), "")?;
    reached(&f, "watcher.ended", &task).await?;
    assert_eq!(places(&journaled(&f), "run.completed"), Vec::<usize>::new());
    std::fs::write(workspace.join("go"), "")?;
    reached(&f, "run.completed", &task).await?;
    let names = journaled(&f);
    whole(&names);
    assert_eq!(places(&names, "watcher.started").len(), 1, "{names:?}");
    assert_eq!(places(&names, "watcher.ended").len(), 1, "{names:?}");
    stop(shutdown, task).await
}

// TEST: RT-I-129
/// Stop comes while the call that started the watcher still works: its result is the stopped run's own, and the start is
/// told once, after the run.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_129_a_start_a_stopped_run_did_not_tell_is_told_after_it() -> TestResult {
    let name = format!("tqa-watch-rt-i-129-stop-{}", std::process::id());
    let (f, (shutdown, task)) =
        watching_in_a_run(vec![shell("sleep 600"), answer()], &name).await?;
    let stored = f.gateway.stored();
    let run_id = stored.iter().find_map(|frame| match frame {
        ServerFrame::Event {
            event: Event::RunStarted { run_id },
            ..
        } => Some(run_id.clone()),
        _ => None,
    });
    let run_id = run_id.ok_or("no run started")?;
    f.gateway
        .send(tqa_types::ClientFrame::RunCancel { run_id })
        .await?;
    reached(&f, "run.cancelled", &task).await?;
    reached(&f, "watcher.started", &task).await?;
    let names = journaled(&f);
    whole(&names);
    let at = places(&names, "watcher.started");
    assert_eq!(at.len(), 1, "{names:?}");
    assert!(at[0] > places(&names, "run.cancelled")[0], "{names:?}");
    stop(shutdown, task).await
}

/// The stored events' names after the last one named `mark`.
fn after(names: &[(tqa_types::Seq, String)], mark: &str) -> Vec<String> {
    let from = names
        .iter()
        .rposition(|(_, name)| name == mark)
        .map_or(0, |at| at + 1);
    names[from..].iter().map(|(_, name)| name.clone()).collect()
}

/// The run was cut at its time limit, its command's call says so, and the watcher's two lines came after it as one wake.
fn cut_then_woken(f: &Fixture) {
    let stored = f.gateway.stored();
    let reasons: Vec<&str> = stored
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::RunFailed { reason, .. },
                ..
            } => Some(reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasons, ["budget.wall_clock"]);
    assert!(
        results(f)
            .iter()
            .any(|result| result.contains("the run ran out of time")),
        "{:?}",
        results(f)
    );
    let names = journaled(f);
    whole(&names);
    assert!(
        places(&names, "watcher.woke")[0] > places(&names, "run.failed")[0],
        "the report waits for the run's end: {names:?}"
    );
    let woke: Vec<Vec<String>> = stored
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::WatcherWoke { lines, .. },
                ..
            } => Some(lines.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(woke, [["one", "two"]], "one wake with both lines");
}

// TEST: RT-I-134
/// The limit falls into a command. The command's call says so, the watcher goes on, what it printed meanwhile comes after
/// the run as one wake, and the next run counts its time from zero.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_134_a_watcher_outlives_a_run_at_its_time_limit() -> TestResult {
    let scripts = vec![
        shell("sleep 30"),
        shell("while [ ! -e go ]; do sleep 0.05; done; echo went"),
        answer(),
    ];
    let f = Fixture::new(scripts).await?;
    f.gateway.set_bound(true);
    // Shorter than a command's own two minutes, so that the run's limit is what ends it.
    let mut limited = serde_json::to_value(support::session()?)?;
    limited["limits"]["wall_clock_secs"] = serde_json::json!(60);
    f.gateway
        .set_session(tqa_types::ClientFrame::parse(&serde_json::to_vec(
            &limited,
        )?)?)?;
    let name = format!("tqa-watch-rt-i-134-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    reached(&f, "tool.start", &task).await?;
    let started = ask(
        &name,
        Request::Start {
            command:
                "echo one; echo two; n=0; while :; do n=$((n + 1)); echo $n > beat; sleep 0.1; done"
                    .into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    let beat = f.directory.path().join("workspace").join("beat");
    support::wait_for(|| beat.exists()).await?;

    f.advance_when_idle(Duration::from_secs(61)).await?;
    reached(&f, "run.failed", &task).await?;
    reached(&f, "watcher.woke", &task).await?;
    cut_then_woken(&f);

    // The next run: 50 s more, which only a time counted from zero has room for.
    f.gateway.send(user()).await?;
    support::wait_for(|| places(&journaled(&f), "tool.start").len() == 2).await?;
    f.advance_when_idle(Duration::from_secs(50)).await?;
    std::fs::write(f.directory.path().join("workspace").join("go"), "")?;
    reached(&f, "run.completed", &task).await?;
    let names = journaled(&f);
    whole(&names);
    assert_eq!(places(&names, "run.failed").len(), 1, "{names:?}");
    assert!(places(&names, "watcher.ended").is_empty(), "{names:?}");
    assert!(
        !after(&names, "run.completed").contains(&"watcher.woke".to_owned()),
        "nothing is told twice: {names:?}"
    );
    let first = std::fs::read_to_string(&beat).unwrap_or_default();
    support::wait_for(|| std::fs::read_to_string(&beat).unwrap_or_default() != first).await?;
    assert!(!task.is_finished(), "the runtime is still running");
    stop(shutdown, task).await
}
