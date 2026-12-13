//! RT-I-077: the runtime's watchers reach the gateway (ADR-0042). A watcher started through `tqa-watch`'s socket is
//! journaled as `watcher.started`; its lines are journaled as `watcher.woke`, a wake of its task; its exit wakes the
//! task too and is journaled as `watcher.ended`; the person's `watchers.stop` and the sandbox's end stop the rest, each
//! journaled with why. Real processes, a fake gateway.
#[path = "support/fixture.rs"]
mod support;
use std::time::Duration;
use support::{Fixture, TestResult, answer, stop, wait_for};
use tqa_runtime::watch_protocol::{Reply, Request, request};
use tqa_types::{ClientFrame, Event, ServerFrame, WatcherEndReason};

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
    Err("the runtime never listened".into())
}

/// Asks the runtime on `name` once it listens, taking its first answer, a refusal included.
async fn ask_once(name: &str, asked: Request) -> Result<Reply, Box<dyn std::error::Error>> {
    for _ in 0..100 {
        let (name, asked) = (name.to_owned(), asked.clone());
        if let Ok(reply) = tokio::task::spawn_blocking(move || request(&name, &asked)).await? {
            return Ok(reply);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("the runtime never listened".into())
}

/// Each journaled wake: its watcher, lines, left-out count and exit.
fn wakes(f: &Fixture) -> Vec<(String, Vec<String>, u32, Option<tqa_types::WatcherExit>)> {
    f.gateway
        .stored()
        .into_iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event:
                    Event::WatcherWoke {
                        watcher,
                        lines,
                        left_out,
                        exit,
                    },
                ..
            } => Some((watcher, lines, left_out, exit)),
            _ => None,
        })
        .collect()
}

fn ended(f: &Fixture, id: &str) -> Option<(WatcherEndReason, Option<String>)> {
    f.gateway
        .frames()
        .into_iter()
        .find_map(|frame| match frame {
            ServerFrame::Event {
                event:
                    Event::WatcherEnded {
                        watcher,
                        reason,
                        status,
                    },
                ..
            } if watcher == id => Some((reason, status)),
            _ => None,
        })
}

/// Waits (in real time: watchers run real processes) for `ready`.
async fn eventually(what: &str, mut ready: impl FnMut() -> bool) -> TestResult {
    for _ in 0..200 {
        if ready() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("never happened: {what}").into())
}

type Launched = (
    tokio_util::sync::CancellationToken,
    tokio::task::JoinHandle<Result<(), tqa_runtime::RuntimeError>>,
);

/// A runtime registered with the fake gateway, its watcher socket on `test`'s own name.
async fn launched(test: &str) -> Result<(Fixture, String, Launched), Box<dyn std::error::Error>> {
    let f = Fixture::new(vec![answer()]).await?;
    f.gateway.set_bound(true);
    let name = format!("tqa-watch-rt-i-077-{test}-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let task = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    Ok((f, name, task))
}

// TEST: RT-I-077
/// A start is journaled with its command; its first line is journaled at once as a wake; the person's Stop watchers
/// ends it, journaled as theirs.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_077_lines_wake_the_task_and_the_person_s_stop_is_journaled() -> TestResult {
    let (f, name, (shutdown, task)) = launched("lines").await?;
    let started = ask(
        &name,
        Request::Start {
            command: "echo ready; sleep 30".into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    f.wait_event("watcher.started").await?;
    assert!(f.gateway.stored().iter().any(|frame| matches!(frame,
        ServerFrame::Event { event: Event::WatcherStarted { watcher, command }, .. }
            if watcher == "w1" && command == "echo ready; sleep 30")));
    eventually("the first wake", || !wakes(&f).is_empty()).await?;
    assert!(
        matches!(&wakes(&f)[0], (watcher, lines, 0, None)
            if watcher == "w1" && lines == &["ready".to_owned()]),
        "{:?}",
        wakes(&f)
    );
    f.gateway.send(ClientFrame::WatchersStop {}).await?;
    eventually("w1's end", || ended(&f, "w1").is_some()).await?;
    assert_eq!(
        ended(&f, "w1"),
        Some((WatcherEndReason::StoppedByPerson, None))
    );
    stop(shutdown, task).await
}

// TEST: RT-I-077
/// One that exits by itself is journaled with its status and wakes the task with its exit and last stderr lines.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_077_an_exit_wakes_the_task_and_is_journaled() -> TestResult {
    let (f, name, (shutdown, task)) = launched("exit").await?;
    let started = ask(
        &name,
        Request::Start {
            command: "echo going >&2; exit 3".into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w1"));
    eventually("its end", || ended(&f, "w1").is_some()).await?;
    let Some((reason, Some(status))) = ended(&f, "w1") else {
        return Err("its end has no status".into());
    };
    assert_eq!(reason, WatcherEndReason::Exited);
    assert!(status.contains('3'), "{status}");
    eventually("its exit's wake", || !wakes(&f).is_empty()).await?;
    assert!(
        matches!(&wakes(&f)[0], (watcher, _, _, Some(exit))
            if watcher == "w1" && exit.status == status && exit.last == ["going".to_owned()]),
        "{:?}",
        wakes(&f)
    );
    stop(shutdown, task).await
}

// TEST: RT-I-077
/// At the runtime's stop the rest are stopped, their ends journaled as the sandbox's, their processes gone.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_077_the_sandbox_s_end_stops_the_rest() -> TestResult {
    let (f, name, (shutdown, task)) = launched("end").await?;
    let started = ask(
        &name,
        Request::Start {
            command: "sleep 3077".into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w1"));
    // Its start is journaled: the session's registration is done.
    f.wait_event("watcher.started").await?;
    let listed = ask(&name, Request::List {})
        .await?
        .watchers
        .ok_or("no list")?;
    assert_eq!(listed.len(), 1);
    // Its shell becomes `sleep` a moment after the start: a loaded runner found it still the shell (CI, 13 Dec 2026), so
    // the test waits for it within the suite's bound rather than looking once.
    let find = || {
        std::fs::read_dir("/proc")
            .ok()?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
            .find(|pid| {
                std::fs::read(format!("/proc/{pid}/cmdline"))
                    .is_ok_and(|line| line == b"sleep\x003077\x00")
            })
    };
    let deadline =
        tokio::time::Instant::now() + tqa_testkit::deadline::scaled(Duration::from_secs(5));
    let pid = loop {
        if let Some(pid) = find() {
            break pid;
        }
        if tokio::time::Instant::now() > deadline {
            return Err("its process isn't found".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    stop(shutdown, task).await?;
    // Its end is journaled before the runtime stops: the link, cancelled at the stop, may not carry it, and the next
    // runtime in the sandbox sends it from the journal, as any frame journaled last.
    let wal = std::fs::read_to_string(f.directory.path().join("state/events.jsonl"))?;
    let journaled = wal
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .any(|line| {
            let at = |path: &str| {
                line.pointer(path)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            };
            at("/frame/event/type").as_deref() == Some("watcher.ended")
                && at("/frame/event/watcher").as_deref() == Some("w1")
                && at("/frame/event/reason").as_deref() == Some("sandbox_ended")
        });
    assert!(journaled, "its end isn't in the journal");
    wait_for(|| !std::path::Path::new(&format!("/proc/{pid}")).exists()).await
}

fn workstation_session() -> Result<ClientFrame, Box<dyn std::error::Error>> {
    let mut value = serde_json::to_value(support::session()?)?;
    value["environment"] = serde_json::json!({
        "template": "workstation", "digest": format!("sha256:{}", "b".repeat(64)),
        "capabilities": ["shell", "python", "node", "build"],
    });
    Ok(ClientFrame::parse(&serde_json::to_vec(&value)?)?)
}

fn seq_of(f: &Fixture, name: &str) -> Option<tqa_types::Seq> {
    f.gateway
        .stored()
        .into_iter()
        .find_map(|frame| match frame {
            ServerFrame::Event { seq, event, .. } if support::event_name(&event) == name => {
                Some(seq)
            }
            _ => None,
        })
}

// TEST: RT-I-077
/// `tqa-watch`'s socket is open before the runtime registers: a start then is refused, as no session has said watchers
/// may wake the task (RT-I-081); one started once it registers is journaled after the session's first environment,
/// never in its place, and the runtime goes on.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_077_a_watcher_started_before_registration_follows_the_environment() -> TestResult {
    let f = Fixture::new(vec![answer()]).await?;
    f.gateway.set_bound(true);
    f.gateway.set_session(workstation_session()?)?;
    f.gateway.set_link_available(false);
    let name = format!("tqa-watch-rt-i-077b-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    let early = ask_once(
        &name,
        Request::Start {
            command: "echo early; sleep 30".into(),
        },
    )
    .await?;
    assert!(!early.ok, "{early:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    f.gateway.set_link_available(true);
    // The redial waits on the fake clock.
    for _ in 0..40 {
        if f.gateway.registrations() >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        f.clock.advance(Duration::from_millis(250))?;
    }
    f.gateway.wait_for_registrations(1).await?;
    let started = ask(
        &name,
        Request::Start {
            command: "echo early; sleep 30".into(),
        },
    )
    .await?;
    assert!(started.ok, "{started:?}");
    eventually("step 7", || {
        seq_of(&f, "environment.changed").is_some() && seq_of(&f, "watcher.started").is_some()
    })
    .await?;
    assert!(seq_of(&f, "environment.changed") < seq_of(&f, "watcher.started"));
    eventually("step 8", || !wakes(&f).is_empty()).await?;
    assert!(!task.is_finished(), "the runtime goes on");
    stop(shutdown, task).await?;
    Ok(())
}

// TEST: RT-I-081
/// A session that doesn't say watchers may wake the task (a gateway older than revision 17, which couldn't read their
/// events, or one with `[tasks] watcher_wakes_per_hour = 0`) gets none: `tqa-watch` is refused with why and how to go
/// on, and nothing is started or journaled (review of #270, F4, F10).
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_081_without_the_session_s_say_so_no_watcher_starts() -> TestResult {
    let f = Fixture::new(vec![answer()]).await?;
    let mut said = serde_json::to_value(support::session()?)?;
    said.as_object_mut().ok_or("an object")?.remove("watchers");
    f.gateway
        .set_session(tqa_types::ClientFrame::parse(said.to_string().as_bytes())?)?;
    f.gateway.set_bound(true);
    let name = format!("tqa-watch-rt-i-081-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    let started = ask_once(
        &name,
        Request::Start {
            command: "echo ready; sleep 30".into(),
        },
    )
    .await?;
    assert!(!started.ok, "{started:?}");
    let why = started.error.unwrap_or_default();
    assert!(why.contains("watchers are off"), "{why}");
    assert!(why.contains("don't wait"), "says how to go on: {why}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !f.gateway.frames().iter().any(|frame| matches!(
            frame,
            ServerFrame::Event {
                event: Event::WatcherStarted { .. } | Event::WatcherWoke { .. },
                ..
            }
        )),
        "nothing journaled"
    );
    stop(shutdown, task).await
}
