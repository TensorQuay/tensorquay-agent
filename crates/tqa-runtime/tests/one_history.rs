//! RT-I-117: the history goes along with each run and comes back whole. A runtime that has done three runs sends the model what one
//! that loads the same journal sends.
#[path = "support/fixture.rs"]
mod support;
use support::*;
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, Event, ServerFrame};

const NOTE: &str = "the lighthouse has 98 steps";

fn message(text: &str) -> ClientFrame {
    ClientFrame::UserMessage {
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
        host_keys: Vec::new(),
        left_out: None,
    }
}
fn said(text: &str) -> Script {
    Script::new(vec![Scripted::Text(text.into())])
}
fn completed(frames: &[ServerFrame]) -> usize {
    let ends = frames.iter().filter(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::RunCompleted { .. },
                ..
            }
        )
    });
    ends.count()
}
/// Sends `text` and waits for its answer. A runtime that is still putting the last run away says so, and is asked again.
async fn ask(f: &Fixture, text: &str) -> TestResult {
    let before = completed(&f.gateway.stored());
    let busy = |f: &Fixture| {
        let frames = f.gateway.frames();
        let refusals = frames
            .iter()
            .filter(|frame| matches!(frame, ServerFrame::Error { .. }));
        refusals.count()
    };
    loop {
        let refused = busy(f);
        f.gateway.send(message(text)).await?;
        wait_for(|| completed(&f.gateway.stored()) > before || busy(f) > refused).await?;
        if completed(&f.gateway.stored()) > before {
            return Ok(());
        }
    }
}

// TEST: RT-I-117
#[tokio::test]
async fn rt_i_117_the_next_run_has_every_event_of_the_runs_before() -> TestResult {
    let read = Script::new(vec![Scripted::ToolCall {
        name: "read_file".into(),
        arguments_json: r#"{"path":"note.txt"}"#.into(),
        split_into: 1,
    }]);
    let f = Fixture::new(vec![
        said("first answer"),
        read,
        said("second answer"),
        said("third answer"),
        said("fourth answer"),
    ])
    .await?;
    std::fs::write(f.directory.path().join("workspace/note.txt"), NOTE)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    for text in ["one", "two", "three"] {
        ask(&f, text).await?;
    }
    let journal = f.gateway.stored();
    ask(&f, "four").await?;
    stop(shutdown, task).await?;
    // The page's copy of a tool's output is whole, though the memory has none.
    assert!(journal.iter().any(|frame| matches!(
        frame,
        ServerFrame::Event { event: Event::ToolOutput { data, .. }, .. } if data.contains(NOTE)
    )));

    let again = Fixture::with_history(vec![said("fourth answer")], journal).await?;
    std::fs::write(again.directory.path().join("workspace/note.txt"), NOTE)?;
    again.gateway.set_bound(true);
    let (shutdown, task) = again.launch()?;
    again.gateway.wait_for_registrations(1).await?;
    ask(&again, "four").await?;
    stop(shutdown, task).await?;

    let sent = f.gateway.model_requests();
    let loaded = again.gateway.model_requests();
    assert_eq!((sent.len(), loaded.len()), (5, 1));
    let text = sent[4].body["messages"].to_string();
    for word in ["one", "first answer", NOTE, "second answer", "third answer"] {
        assert!(text.contains(word), "lost: {word}");
    }
    assert_eq!(sent[4].body["messages"], loaded[0].body["messages"]);
    f.gateway.shutdown().await?;
    again.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-117
/// A run's preparation journals events of its own, before the person's message: here a connector that is out. They are in the
/// next run's history once, or it would end at a gap.
#[tokio::test]
async fn rt_i_117_what_a_runs_preparation_journals_stands_once() -> TestResult {
    let f = Fixture::new(vec![
        said("first answer"),
        said("second answer"),
        said("third answer"),
    ])
    .await?;
    let mut session = serde_json::to_value(session()?)?;
    session["mcp"] = serde_json::json!([{"name": "ledger", "transport": {"kind": "gateway", "connector": "ledger"}}]);
    f.gateway
        .set_session(ClientFrame::parse(&serde_json::to_vec(&session)?)?)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    for text in ["harbour", "lantern", "orchard"] {
        ask(&f, text).await?;
    }
    stop(shutdown, task).await?;
    let journal = f.gateway.stored();
    let servers = journal.iter().filter(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::McpServer { .. },
                ..
            }
        )
    });
    assert!(
        servers.count() >= 1,
        "control: the preparation journaled something"
    );
    let sent = f.gateway.model_requests();
    assert_eq!(sent.len(), 3);
    let text = sent[2].body["messages"].to_string();
    for word in [
        "harbour",
        "first answer",
        "lantern",
        "second answer",
        "orchard",
    ] {
        assert_eq!(text.matches(word).count(), 1, "{word}: {text}");
    }
    Ok(())
}
