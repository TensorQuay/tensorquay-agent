//! RT-I-087: a task on a model that answers a tool's result with no text and finish `stop`: an empty answer is retried
//! once and a second fails the run (CORE-E-029); text on the retry completes it. The route check of the same model is
//! GW-U-303.
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use std::time::Duration;
use support::*;
use tqa_llm::FinishReason;
use tqa_testkit::{Script, Scripted};
use tqa_types::{ErrorCode, Event, ServerFrame};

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

/// Runs one task on `scripts` and answers how it ended, with every event it journaled.
async fn run_on(
    scripts: Vec<Script>,
) -> Result<(Option<Event>, Vec<String>), Box<dyn std::error::Error>> {
    let f = Fixture::new(scripts).await?;
    f.gateway.set_session(session()?)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    let ended = |f: &Fixture| {
        f.gateway
            .stored()
            .into_iter()
            .find_map(|frame| match frame {
                ServerFrame::Event {
                    event: event @ (Event::RunCompleted { .. } | Event::RunFailed { .. }),
                    ..
                } => Some(event),
                _ => None,
            })
    };
    let mut end = None;
    for _ in 0..40 {
        end = ended(&f);
        if end.is_some() {
            break;
        }
        // The retry's delay is the shortest sleep pending: moved past it, and never past a write's longer bound.
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Some(next) = f.sleeper.pending_durations().into_iter().min() {
            f.clock.advance(next)?;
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
async fn rt_i_087_nothing_after_a_tool_result_every_time_fails_the_run() -> TestResult {
    let (end, journaled) = run_on(vec![
        list_files(),
        nothing_more(),
        nothing_more(),
        nothing_more(),
    ])
    .await?;
    assert!(
        matches!(
            &end,
            Some(Event::RunFailed { code: ErrorCode::ProviderError, reason, .. }) if reason == "empty_response"
        ),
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
