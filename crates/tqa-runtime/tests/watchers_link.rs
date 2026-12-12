//! RT-I-077: the runtime's watchers reach the gateway (ADR-0042). A watcher started through `tqa-watch`'s socket is
//! journaled as `watcher.started`; its lines go to the gateway as `task.wake`, never journaled; its exit wakes the task
//! too and is journaled as `watcher.ended`; the person's `watchers.stop` and the sandbox's end stop the rest, each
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
            return Ok(reply);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("the runtime never listened".into())
}

fn wakes(f: &Fixture) -> Vec<ServerFrame> {
    f.gateway
        .frames()
        .into_iter()
        .filter(|frame| matches!(frame, ServerFrame::TaskWake { .. }))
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
async fn eventually(mut ready: impl FnMut() -> bool) -> TestResult {
    for _ in 0..200 {
        if ready() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("never happened".into())
}

// TEST: RT-I-077
/// The whole life of three watchers over the link: lines wake, an exit wakes and is journaled, the person's stop and
/// the sandbox's end are journaled, and no watcher outlives the runtime.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_077_watchers_wake_the_task_and_are_journaled() -> TestResult {
    let f = Fixture::new(vec![answer()]).await?;
    f.gateway.set_bound(true);
    let name = format!("tqa-watch-rt-i-077-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;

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
    eventually(|| !wakes(&f).is_empty()).await?;
    assert!(
        matches!(&wakes(&f)[0], ServerFrame::TaskWake { watcher, lines, left_out: 0, exit: None }
            if watcher == "w1" && lines == &["ready".to_owned()]),
        "{:?}",
        wakes(&f)
    );
    assert!(
        !f.gateway
            .stored()
            .iter()
            .any(|frame| matches!(frame, ServerFrame::TaskWake { .. })),
        "a wake is never journaled"
    );

    f.gateway.send(ClientFrame::WatchersStop {}).await?;
    eventually(|| ended(&f, "w1").is_some()).await?;
    assert_eq!(
        ended(&f, "w1"),
        Some((WatcherEndReason::StoppedByPerson, None))
    );

    let second = ask(
        &name,
        Request::Start {
            command: "echo going >&2; exit 3".into(),
        },
    )
    .await?;
    assert_eq!(second.id.as_deref(), Some("w2"));
    eventually(|| ended(&f, "w2").is_some()).await?;
    let Some((reason, Some(status))) = ended(&f, "w2") else {
        return Err("w2's end has no status".into());
    };
    assert_eq!(reason, WatcherEndReason::Exited);
    assert!(status.contains('3'), "{status}");
    eventually(|| wakes(&f).len() == 2).await?;
    assert!(
        matches!(&wakes(&f)[1], ServerFrame::TaskWake { watcher, exit: Some(exit), .. }
            if watcher == "w2" && exit.status == status && exit.last == ["going".to_owned()]),
        "its exit wakes the task with its last stderr lines: {:?}",
        wakes(&f)
    );

    let third = ask(
        &name,
        Request::Start {
            command: "sleep 30".into(),
        },
    )
    .await?;
    assert_eq!(third.id.as_deref(), Some("w3"));
    let listed = ask(&name, Request::List {})
        .await?
        .watchers
        .ok_or("no list")?;
    assert_eq!(listed.len(), 1);
    let pid = std::fs::read_dir("/proc")?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .find(|pid| {
            std::fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|line| line == b"sleep\x0030\x00")
        });
    stop(shutdown, task).await?;
    eventually(|| ended(&f, "w3").is_some()).await?;
    assert_eq!(
        ended(&f, "w3"),
        Some((WatcherEndReason::SandboxEnded, None))
    );
    if let Some(pid) = pid {
        wait_for(|| !std::path::Path::new(&format!("/proc/{pid}")).exists()).await?;
    }
    Ok(())
}
