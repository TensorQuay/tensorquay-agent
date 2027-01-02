//! RT-I-087: a task on a model that answers a tool's result with no text and finish `stop`: it is asked once more, and its
//! second silence completes the run (CORE-E-081); text on the retry is its answer. The route check of the same model is
//! GW-U-303. RT-I-160: a watcher's report met with silence, the next one right behind it.
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use std::time::Duration;
use support::*;
use tqa_llm::FinishReason;
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, Event, ServerFrame, TurnOrigin};

/// The model's answer to a tool's result: no text, no call, finish `stop`.
fn nothing_more() -> Script {
    Script::new(vec![Scripted::Finish(FinishReason::Stop)])
}

/// The model lists the files first.
fn list_files() -> Script {
    Script::new(vec![Scripted::ToolCall {
        name: "glob".into(),
        arguments_json: json!({"pattern":"*"}).to_string(),
        split_into: 1,
    }])
}

/// The session a gateway of this version gives, so that a run has every tool a real one has, also those it isn't offered:
/// with a bare session no case here saw that each task knows the helpers' `send_to_lead`.
fn current_session() -> Result<ClientFrame, Box<dyn std::error::Error>> {
    let mut session = serde_json::to_value(session()?)?;
    session["gateway_revision"] = json!(tqa_types::PROTOCOL_REVISION);
    Ok(ClientFrame::parse(
        serde_json::to_string(&session)?.as_bytes(),
    )?)
}

/// Runs one task on `scripts` and answers how it ended, with every event it journaled.
async fn run_on(
    scripts: Vec<Script>,
) -> Result<(Option<Event>, Vec<String>), Box<dyn std::error::Error>> {
    run_as("none", scripts).await
}

/// As `run_on`, the gateway naming the task's `role` in a team; `none` is a task outside one.
async fn run_as(
    role: &str,
    scripts: Vec<Script>,
) -> Result<(Option<Event>, Vec<String>), Box<dyn std::error::Error>> {
    let (mut ends, journaled) = runs_on(role, scripts, vec![user()]).await?;
    Ok((ends.pop(), journaled))
}

/// Runs one task on `scripts` for `messages`, each sent as soon as the run before it ended, as the gateway does, and answers how
/// each run ended.
async fn runs_on(
    role: &str,
    scripts: Vec<Script>,
    messages: Vec<ClientFrame>,
) -> Result<(Vec<Event>, Vec<String>), Box<dyn std::error::Error>> {
    let wanted = messages.len();
    let f = Fixture::new(scripts).await?;
    f.gateway.set_session(current_session()?)?;
    f.gateway.set_bound(true);
    f.gateway.set_team_role(Some(role));
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    let mut messages = messages.into_iter();
    let first = messages.next().ok_or("no message")?;
    f.gateway.send(first).await?;
    let ended = |f: &Fixture| -> Vec<Event> {
        f.gateway
            .stored()
            .into_iter()
            .filter_map(|frame| match frame {
                ServerFrame::Event {
                    event: event @ (Event::RunCompleted { .. } | Event::RunFailed { .. }),
                    ..
                } => Some(event),
                _ => None,
            })
            .collect()
    };
    // Each retry journals its delay before it sleeps: the clock moves past exactly that sleep once it is pending, and
    // never past another (a write's bound), however slow the runner is.
    let retries = |f: &Fixture| -> Vec<u64> {
        f.gateway
            .stored()
            .into_iter()
            .filter_map(|frame| match frame {
                ServerFrame::Event {
                    event: Event::ProviderRetry { delay_ms, .. },
                    ..
                } => Some(delay_ms),
                _ => None,
            })
            .collect()
    };
    let mut advanced = 0;
    let deadline =
        tokio::time::Instant::now() + tqa_testkit::deadline::scaled(Duration::from_secs(10));
    let mut end = ended(&f);
    while end.len() < wanted && tokio::time::Instant::now() < deadline {
        if let Some(&delay_ms) = retries(&f).get(advanced) {
            let delay = Duration::from_millis(delay_ms);
            wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
            f.clock.advance(delay)?;
            advanced += 1;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        let before = end.len();
        end = ended(&f);
        if end.len() > before
            && let Some(next) = messages.next()
        {
            f.gateway.send(next).await?;
        }
    }
    let journaled = f
        .gateway
        .stored()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event { event, .. } => Some(event_name(event)),
            _ => None,
        })
        .collect();
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok((end, journaled))
}

// TEST: RT-I-087
#[tokio::test]
async fn rt_i_087_nothing_after_a_tool_result_every_time_completes_the_run() -> TestResult {
    let (end, journaled) = run_on(vec![
        list_files(),
        nothing_more(),
        nothing_more(),
        nothing_more(),
    ])
    .await?;
    assert!(
        matches!(end, Some(Event::RunCompleted { .. })),
        "the run ended {end:?}, after {journaled:?}"
    );
    assert_eq!(
        journaled
            .iter()
            .filter(|name| *name == "provider.retry")
            .count(),
        1,
        "{journaled:?}"
    );
    Ok(())
}

// TEST: RT-I-087
/// With the team tools a real gateway's answer gives the run: a task outside a team, one that may lead, a lead, and one
/// between rounds complete; a helper whose lead heard nothing doesn't.
#[tokio::test]
async fn rt_i_087_only_a_helpers_silence_fails_by_its_role() -> TestResult {
    for (role, completes) in [
        ("none", true),
        ("may_lead", true),
        ("lead", true),
        ("ended", true),
        ("member", false),
    ] {
        let script = vec![list_files(), nothing_more(), nothing_more(), nothing_more()];
        let (end, journaled) = run_as(role, script).await?;
        assert_eq!(
            matches!(end, Some(Event::RunCompleted { .. })),
            completes,
            "{role}: the run ended {end:?}, after {journaled:?}"
        );
    }
    Ok(())
}

// TEST: RT-I-087
#[tokio::test]
async fn rt_i_087_nothing_once_then_text_on_the_retry_completes_the_run() -> TestResult {
    let (end, journaled) = run_on(vec![
        list_files(),
        nothing_more(),
        Script::new(vec![Scripted::Text("Two files.".into())]),
    ])
    .await?;
    assert!(
        matches!(end, Some(Event::RunCompleted { .. })),
        "the run ended {end:?}, after {journaled:?}"
    );
    assert_eq!(
        journaled
            .iter()
            .filter(|name| *name == "provider.retry")
            .count(),
        1,
        "{journaled:?}"
    );
    Ok(())
}

// TEST: RT-I-160
/// Two reports of a watcher, one right behind the other, each met with silence: both runs complete, and both are in the journal.
#[tokio::test]
async fn rt_i_160_reports_met_with_silence_complete_one_after_the_other() -> TestResult {
    let report = |text: &str| -> ClientFrame {
        let mut frame = user();
        if let ClientFrame::UserMessage {
            origin, text: said, ..
        } = &mut frame
        {
            *origin = Some(Box::new(TurnOrigin::Watcher {
                watcher: "w1".into(),
            }));
            *said = text.into();
        }
        frame
    };
    let scripts = (0..4).map(|_| nothing_more()).collect();
    let (ends, journaled) =
        runs_on("none", scripts, vec![report("first"), report("second")]).await?;
    assert!(
        matches!(
            ends[..],
            [Event::RunCompleted { .. }, Event::RunCompleted { .. }]
        ),
        "the runs ended {ends:?}, after {journaled:?}"
    );
    Ok(())
}
