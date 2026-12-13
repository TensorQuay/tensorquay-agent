use super::{bind, serve};
use crate::SupervisedGroups;
use crate::watch_protocol::{MAX_COMMAND, Reply, Request, request};
use crate::watchers::{WatcherSettings, Watchers};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A runtime's watcher service on its own abstract name, its watchers, and its stop (inside a Tokio runtime).
fn served(
    test: &str,
) -> Result<(String, Watchers, CancellationToken, tempfile::TempDir), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let (events, mut drained) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move { while drained.recv().await.is_some() {} });
    let watchers = Watchers::new(
        WatcherSettings {
            workspace: dir.path().to_owned(),
            logs: dir.path().join("tqa-watch"),
            gap: Duration::from_secs(10),
            max: crate::watchers::MAX_WATCHERS,
        },
        SupervisedGroups::default(),
        events,
        Arc::new(|_command: &mut tokio::process::Command| {}),
    );
    // As a session that lets watchers wake the task (RT-I-081).
    watchers.allow(true);
    let name = format!("tqa-watch-test-{}-{test}", std::process::id());
    let cancel = CancellationToken::new();
    tokio::spawn(serve(bind(&name)?, watchers.clone(), cancel.clone()));
    Ok((name, watchers, cancel, dir))
}

/// `request` from a blocking thread, as `tqa-watch` sends it.
async fn ask(name: &str, asked: Request) -> Result<Reply, Box<dyn std::error::Error>> {
    let name = name.to_owned();
    Ok(tokio::task::spawn_blocking(move || request(&name, &asked)).await??)
}

// TEST: RT-I-076
/// `tqa-watch`'s requests reach the task's watchers over the abstract socket: a start answers the watcher's id and log,
/// a list shows it with its command, a stop ends it.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_076_tqa_watch_starts_lists_and_stops_watchers() -> TestResult {
    let (name, watchers, cancel, dir) = served("cycle")?;
    let started = ask(
        &name,
        Request::Start {
            command: "sleep 30".into(),
        },
    )
    .await?;
    assert!(started.ok, "{started:?}");
    assert_eq!(started.id.as_deref(), Some("w1"));
    assert_eq!(
        started.log.as_deref(),
        dir.path().join("tqa-watch").join("w1.log").to_str()
    );
    assert_eq!(watchers.list().await.len(), 1, "the runtime runs it");
    let listed = ask(&name, Request::List {}).await?;
    let shown = listed.watchers.ok_or("no list")?;
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].id.as_str(), shown[0].command.as_str()),
        ("w1", "sleep 30")
    );
    let stopped = ask(&name, Request::Stop { id: "w1".into() }).await?;
    assert!(stopped.ok, "{stopped:?}");
    assert!(watchers.list().await.is_empty());
    cancel.cancel();
    Ok(())
}

// TEST: RT-I-076
/// What can't be done is answered with why: an unknown id, an empty or too long command, the fourth watcher, a
/// request that isn't one; and with no runtime listening, `tqa-watch` says it works only inside a task's sandbox.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_076_refusals_say_why() -> TestResult {
    let (name, watchers, cancel, _dir) = served("refusals")?;
    let unknown = ask(&name, Request::Stop { id: "w9".into() }).await?;
    assert!(!unknown.ok);
    assert_eq!(
        unknown.error.as_deref(),
        Some("no running watcher has that id")
    );
    for command in [String::new(), "   ".into(), "x".repeat(MAX_COMMAND + 1)] {
        let refused = ask(&name, Request::Start { command }).await?;
        assert!(!refused.ok && refused.error.is_some(), "{refused:?}");
    }
    for _ in 0..3 {
        assert!(
            ask(
                &name,
                Request::Start {
                    command: "sleep 30".into()
                }
            )
            .await?
            .ok
        );
    }
    let fourth = ask(
        &name,
        Request::Start {
            command: "sleep 30".into(),
        },
    )
    .await?;
    assert_eq!(
        fourth.error.as_deref(),
        Some("this task already runs 3 watchers; stop one first")
    );
    let raw = {
        let name = name.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<String> {
            use std::io::{BufRead as _, Write as _};
            use std::os::linux::net::SocketAddrExt as _;
            let address = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())?;
            let mut stream = std::os::unix::net::UnixStream::connect_addr(&address)?;
            stream.write_all(b"{\"op\":\"format_disk\"}\n")?;
            let mut line = String::new();
            std::io::BufReader::new(stream).read_line(&mut line)?;
            Ok(line)
        })
        .await??
    };
    let answer: Reply = serde_json::from_str(&raw)?;
    assert!(!answer.ok && answer.error.is_some(), "{raw}");
    watchers
        .stop_all(crate::watchers::StoppedBy::SandboxEnd)
        .await;
    cancel.cancel();
    let nobody = format!("tqa-watch-test-{}-nobody", std::process::id());
    let none = tokio::task::spawn_blocking(move || request(&nobody, &Request::List {})).await?;
    assert!(
        matches!(none, Err(crate::watch_protocol::ClientError::Unreachable)),
        "{none:?}"
    );
    Ok(())
}
