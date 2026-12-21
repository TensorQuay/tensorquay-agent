//! RT-I-087: a task on a model that answers a tool's result with no text and finish `stop` (the route check's round trip
//! against the same model is GW-U-303).
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use std::time::Duration;
use support::*;
use tqa_llm::FinishReason;
use tqa_testkit::{Script, Scripted};
use tqa_types::{Event, ServerFrame};

/// The model's answer to a tool's result: no text, no call, finish `stop`.
fn nothing_more() -> Script {
    Script::new(vec![Scripted::Finish(FinishReason::Stop)])
}

/// The run's end as stored: `run.completed` or `run.failed`.
fn ended(f: &Fixture) -> Option<Event> {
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
}

// TEST: RT-I-087
#[tokio::test]
async fn rt_i_087_a_task_completes_when_the_model_answers_a_tool_result_with_nothing() -> TestResult
{
    // The model lists the files, then has nothing to add, every time it is asked again.
    let f = Fixture::new(vec![
        Script::new(vec![Scripted::ToolCall {
            name: "glob".into(),
            arguments_json: json!({"pattern":"*"}).to_string(),
            split_into: 1,
        }]),
        nothing_more(),
        nothing_more(),
        nothing_more(),
    ])
    .await?;
    f.gateway.set_session(session()?)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    // A retry waits on the fake clock: moved on while nothing else is in flight, until the run ends.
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
    let journaled: Vec<String> = f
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
    assert!(
        matches!(end, Some(Event::RunCompleted { .. })),
        "the run ended {end:?}, after {journaled:?}"
    );
    Ok(())
}
