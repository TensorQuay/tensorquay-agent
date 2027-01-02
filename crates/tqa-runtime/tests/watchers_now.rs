//! RT-I-107: the runtime tells the gateway which watchers run now, outside the journal (`watchers.now`, revision 19). While
//! a run goes its events must follow one another without a gap (RT-I-079), so a watcher's `watcher.started` and
//! `watcher.ended` wait for the running call's result (RT-I-129), and the person's Stop watchers seemed to do nothing until
//! then.
//! Real processes, a fake gateway.
#[path = "support/fixture.rs"]
mod support;
use serde_json::{Value, json};
use std::time::Duration;
use support::{Fixture, TestResult, answer, session, stop, user};
use tqa_runtime::watch_protocol::{Reply, Request, request};
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, ServerFrame};

type Launched = (
    tokio_util::sync::CancellationToken,
    tokio::task::JoinHandle<Result<(), tqa_runtime::RuntimeError>>,
);

fn shell(command: &str) -> Script {
    Script::new(vec![Scripted::ToolCall {
        name: "shell".into(),
        arguments_json: json!({ "command": command }).to_string(),
        split_into: 1,
    }])
}

/// Starts a watcher through the runtime's socket `name`, waiting until the runtime takes one (RT-I-081).
async fn start(name: &str, command: &str) -> Result<Reply, Box<dyn std::error::Error>> {
    let asked = Request::Start {
        command: command.into(),
    };
    for _ in 0..100 {
        let (name, asked) = (name.to_owned(), asked.clone());
        if let Ok(reply) = tokio::task::spawn_blocking(move || request(&name, &asked)).await?
            && !reply
                .error
                .as_deref()
                .is_some_and(|why| why.starts_with("watchers are off"))
        {
            return Ok(reply);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("the watcher socket never answered".into())
}

/// A runtime whose gateway announces `revision`, its watcher socket on `test`'s own name.
async fn launched(
    test: &str,
    revision: Option<u16>,
    scripts: Vec<Script>,
) -> Result<(Fixture, String, Launched), Box<dyn std::error::Error>> {
    let f = Fixture::new(scripts).await?;
    f.gateway.set_bound(true);
    if let Some(revision) = revision {
        let mut config = serde_json::to_value(session()?)?;
        config["gateway_revision"] = json!(revision);
        f.gateway
            .set_session(ClientFrame::parse(&serde_json::to_vec(&config)?)?)?;
    }
    let name = format!("tqa-watch-rt-i-107-{test}-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let task = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    Ok((f, name, task))
}

/// Every frame the gateway got, in order, as it was sent.
fn sent(f: &Fixture) -> Vec<Value> {
    f.gateway
        .frames()
        .iter()
        .filter_map(|frame| serde_json::to_value(frame).ok())
        .collect()
}

/// Where the first frame that `is` one stands from `from` on; waits for it in real time.
async fn at(
    f: &Fixture,
    what: &str,
    from: usize,
    is: impl Fn(&Value) -> bool,
) -> Result<usize, Box<dyn std::error::Error>> {
    for _ in 0..200 {
        if let Some(found) = sent(f).iter().skip(from).position(&is) {
            return Ok(from + found);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("never sent: {what}; sent: {:?}", sent(f)).into())
}

/// Whether a frame says that exactly the watchers `ids` run.
fn running(frame: &Value, ids: &[&str]) -> bool {
    frame["type"] == "watchers.now"
        && frame["watchers"]
            .as_array()
            .is_some_and(|watchers| watchers.iter().map(|one| &one["id"]).eq(ids.iter()))
}

fn event(frame: &Value, name: &str) -> bool {
    frame["event"]["type"] == name
}

// TEST: RT-I-107
/// Both are told while the call that saw them still runs; the run journals them once it has its result (RT-I-129), and its
/// events stay without a gap.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_107_a_start_and_the_person_s_stop_are_told_during_the_run() -> TestResult {
    let (f, name, (shutdown, task)) = launched(
        "run",
        Some(19),
        vec![shell("sleep 5; echo slept"), answer()],
    )
    .await?;
    f.gateway.send(user()).await?;
    let going = at(&f, "tool.start", 0, |frame| event(frame, "tool.start")).await?;
    let command = "echo ready; sleep 60";
    let started = start(&name, command).await?;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    let told = at(&f, "w1 runs", going, |frame| running(frame, &["w1"])).await?;
    let one = &sent(&f)[told]["watchers"][0];
    assert_eq!(one["command"], command, "{one}");
    assert!(one["started_at"].is_string(), "{one}");

    f.gateway.send(ClientFrame::WatchersStop {}).await?;
    let none = at(&f, "none runs", told, |frame| running(frame, &[])).await?;
    let result = at(&f, "tool.result", none, |frame| event(frame, "tool.result")).await?;
    let ended = at(&f, "watcher.ended", result, |frame| {
        event(frame, "watcher.ended")
    })
    .await?;
    let over = at(&f, "run.completed", ended, |frame| {
        event(frame, "run.completed")
    })
    .await?;
    assert!(going < told && told < none && none < result && result < ended && ended < over);
    let before: Vec<Value> = sent(&f).into_iter().take(result).collect();
    for notice in ["watcher.started", "watcher.ended", "run.failed"] {
        assert!(!before.iter().any(|frame| event(frame, notice)), "{notice}");
    }
    let seqs: Vec<tqa_types::Seq> = f
        .gateway
        .stored()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event { seq, .. } => Some(*seq),
            _ => None,
        })
        .collect();
    assert!(
        seqs.windows(2).all(|pair| pair[0].next() == Some(pair[1])),
        "{seqs:?}"
    );
    stop(shutdown, task).await
}

// TEST: RT-I-107
/// A watcher that ends by itself is told too. After each registration the list is told as it stands, since the gateway may
/// have started again and knows nothing.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_107_an_exit_is_told_and_the_list_after_each_registration() -> TestResult {
    let (f, name, (shutdown, task)) = launched("again", Some(19), vec![answer()]).await?;
    start(&name, "sleep 60").await?;
    start(&name, "until [ -e go ]; do sleep 0.1; done").await?;
    let both = at(&f, "both run", 0, |frame| running(frame, &["w1", "w2"])).await?;

    f.gateway.disconnect();
    let delay = Duration::from_millis(125);
    support::wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
    f.clock.advance(delay)?;
    f.gateway.wait_for_registrations(2).await?;
    let again = at(&f, "both, after the link came back", both + 1, |frame| {
        running(frame, &["w1", "w2"])
    })
    .await?;

    std::fs::write(f.directory.path().join("workspace").join("go"), "")?;
    let alone = at(&f, "w1 alone", again, |frame| running(frame, &["w1"])).await?;
    assert!(again < alone);
    stop(shutdown, task).await
}

// TEST: RT-I-107
/// An older gateway doesn't know the frame: it is told nothing, and the journal's notices come as ever.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_107_an_older_gateway_is_told_nothing() -> TestResult {
    for (test, revision) in [("eighteen", Some(18)), ("silent", None)] {
        let (f, name, (shutdown, task)) = launched(test, revision, vec![answer()]).await?;
        start(&name, "sleep 60").await?;
        at(&f, "watcher.started", 0, |frame| {
            event(frame, "watcher.started")
        })
        .await?;
        f.gateway.send(ClientFrame::WatchersStop {}).await?;
        at(&f, "watcher.ended", 0, |frame| {
            event(frame, "watcher.ended")
        })
        .await?;
        assert!(
            !sent(&f).iter().any(|frame| frame["type"] == "watchers.now"),
            "{revision:?}"
        );
        stop(shutdown, task).await?;
    }
    Ok(())
}
