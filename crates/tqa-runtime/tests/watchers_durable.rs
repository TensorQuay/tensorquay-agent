//! RT-I-080: a watcher's wakes are kept until the gateway has them, and a stopped watcher's waiting wakes never go
//! (ADR-0042; review of #270, F1 and F2). Wakes went to the gateway as ephemeral control frames: one made while the
//! link was down was dropped before the redial (a gateway restart lost a chat message's wake), and one made during a
//! run went at once, so a watcher the agent stopped later in that run still started the next run. Real processes, a
//! fake gateway.
#[path = "support/fixture.rs"]
mod support;
use std::time::Duration;
use support::{Fixture, TestResult, answer, stop, user};
use tqa_runtime::watch_protocol::{Reply, Request, request};
use tqa_testkit::{Script, Scripted};
use tqa_types::{Event, ServerFrame, WatcherEndReason};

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
    Err("the runtime never listened".into())
}

/// Each wake the gateway got, as its watcher and lines.
fn wakes(f: &Fixture) -> Vec<(String, Vec<String>)> {
    f.gateway
        .frames()
        .into_iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::WatcherWoke { watcher, lines, .. },
                ..
            } => Some((watcher, lines)),
            _ => None,
        })
        .collect()
}

fn ended(f: &Fixture, id: &str) -> Option<WatcherEndReason> {
    f.gateway
        .frames()
        .into_iter()
        .find_map(|frame| match frame {
            ServerFrame::Event {
                event:
                    Event::WatcherEnded {
                        watcher, reason, ..
                    },
                ..
            } if watcher == id => Some(reason),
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
async fn launched(
    test: &str,
    scripts: Vec<Script>,
) -> Result<(Fixture, String, Launched), Box<dyn std::error::Error>> {
    let f = Fixture::new(scripts).await?;
    f.gateway.set_bound(true);
    let name = format!("tqa-watch-rt-i-080-{test}-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let task = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    Ok((f, name, task))
}

// TEST: RT-I-137
/// A Python watcher that prints without a flush wakes its task while it runs: its output goes through a pipe, where
/// Python held it back until 8 KiB were full, so such a watcher ran and its task heard nothing.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_137_a_python_watcher_s_plain_print_arrives_while_it_runs() -> TestResult {
    let (f, name, (shutdown, task)) = launched("python", vec![answer()]).await?;
    let started = ask(
        &name,
        Request::Start {
            command: "python3 -c 'import time; print(\"New message\"); time.sleep(60)'".into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    eventually("the plain print's wake", || {
        wakes(&f).contains(&("w1".to_owned(), vec!["New message".to_owned()]))
    })
    .await?;
    assert_eq!(ended(&f, "w1"), None, "it still runs");
    shutdown.cancel();
    task.await??;
    Ok(())
}

// TEST: RT-I-080
/// A line printed while the link is down wakes the task once the runtime is linked again.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_080_a_wake_made_while_the_link_is_down_arrives_after_the_redial() -> TestResult {
    let (f, name, (shutdown, task)) = launched("redial", vec![answer()]).await?;
    // w1's wake while linked: the forwarder runs.
    let first = ask(
        &name,
        Request::Start {
            command: "echo up; sleep 30".into(),
        },
    )
    .await?;
    assert_eq!(first.id.as_deref(), Some("w1"), "{first:?}");
    eventually("w1's wake", || {
        wakes(&f).iter().any(|(watcher, _)| watcher == "w1")
    })
    .await?;
    f.gateway.set_link_available(false);
    let printed = f.directory.path().join("workspace").join("printed");
    let started = ask(
        &name,
        Request::Start {
            command: "sleep 1; echo news; touch printed; sleep 30".into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w2"), "{started:?}");
    eventually("the line printed", || printed.exists()).await?;
    // The forwarder has the line by now; the link is still down.
    tokio::time::sleep(Duration::from_millis(500)).await;
    f.gateway.set_link_available(true);
    // The redial waits on the fake clock.
    for _ in 0..40 {
        if f.gateway.registrations() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        f.clock.advance(Duration::from_millis(250))?;
    }
    f.gateway.wait_for_registrations(2).await?;
    eventually("w2's wake after the redial", || {
        wakes(&f)
            .iter()
            .any(|(watcher, lines)| watcher == "w2" && lines == &["news".to_owned()])
    })
    .await?;
    stop(shutdown, task).await
}

// TEST: RT-I-080
/// A watcher that prints during a run and is stopped by the agent later in that run never wakes the task: its waiting
/// wake is dropped with it, and its start and end are journaled after the run.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_080_a_watcher_stopped_during_a_run_sends_none_of_its_waiting_wakes() -> TestResult {
    let (f, name, (shutdown, task)) =
        launched("stopped", vec![shell("sleep 3; echo slept"), answer()]).await?;
    f.gateway.send(user()).await?;
    f.wait_event("tool.start").await?;
    let printed = f.directory.path().join("workspace").join("ticked");
    let started = ask(
        &name,
        Request::Start {
            command: "echo tick; touch ticked; sleep 30".into(),
        },
    )
    .await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    eventually("the line printed", || printed.exists()).await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stopped = ask(&name, Request::Stop { id: "w1".into() }).await?;
    assert!(stopped.ok, "{stopped:?}");
    f.wait_event("run.completed").await?;
    eventually("w1's end", || ended(&f, "w1").is_some()).await?;
    assert_eq!(ended(&f, "w1"), Some(WatcherEndReason::StoppedByAgent));
    // Anything left would have gone with the notices just after the run.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        wakes(&f),
        Vec::<(String, Vec<String>)>::new(),
        "no wake of a stopped watcher"
    );
    stop(shutdown, task).await
}
