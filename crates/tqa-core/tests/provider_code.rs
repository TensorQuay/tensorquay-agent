//! CORE-U-106: the provider's own error code reaches `run.failed` and each `provider.retry` as `provider_code`, beside its
//! words; the bounded `reason` and `code` stay. A failure without one has no such field.
mod support;
use serde_json::{Value, json};
use std::{error::Error, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::Runner;
use tqa_llm::LlmError;
use tqa_testkit::ProviderReply;
use tqa_tools::ToolRegistry;

fn failed(result: LlmError) -> ProviderReply {
    ProviderReply {
        delay: Duration::ZERO,
        result: Err(result),
    }
}

fn http(status: u16, body: &str) -> ProviderReply {
    failed(LlmError::Http {
        status,
        body_excerpt: body.into(),
    })
}

/// The retries and the end of a run that gets `replies`, as they are journaled.
async fn journaled(replies: Vec<ProviderReply>) -> Result<Vec<Value>, Box<dyn Error>> {
    let h = Harness::new(replies, ToolRegistry::new())?;
    let sink = h.sink.clone();
    let runner = Runner::new(h.deps)?;
    drive(
        runner.run(
            &[],
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    Ok(serde_json::to_value(sink.frames())?
        .as_array()
        .ok_or("frames")?
        .iter()
        .map(|frame| frame["event"].clone())
        .filter(|event| event["type"] == "run.failed" || event["type"] == "provider.retry")
        .collect())
}

// TEST: CORE-U-106
#[tokio::test]
async fn core_u_106_each_retry_and_the_end_name_their_own_code() -> TestResult {
    let events = Box::pin(journaled(vec![
        http(
            502,
            r#"{"error":{"code":"engine_overloaded","message":"one"}}"#,
        ),
        http(500, "two"),
        http(502, r#"{"error":{"code":"no_capacity","message":"three"}}"#),
    ]))
    .await?;
    let said: Vec<(&Value, Option<&Value>)> = events
        .iter()
        .map(|event| (&event["reason"], event.get("provider_code")))
        .collect();
    assert_eq!(
        said,
        [
            (&json!("http 502"), Some(&json!("engine_overloaded"))),
            (&json!("http 500"), None),
            (&json!("http 502"), Some(&json!("no_capacity"))),
        ]
    );
    assert_eq!(events[2]["type"], "run.failed");
    assert_eq!(events[2]["code"], "provider_error");
    assert_eq!(events[2]["provider_message"], "three");
    Ok(())
}

// TEST: CORE-U-106
#[tokio::test]
async fn core_u_106_a_refusal_names_its_code_and_what_kind_it_is() -> TestResult {
    for (reply, reason, code, failure) in [
        (
            http(400, r#"{"error":{"code":"context_length_exceeded"}}"#),
            "http 400",
            "context_length_exceeded",
            "refused",
        ),
        (
            http(400, r#"{"error":{"code":"insufficient_quota"}}"#),
            "http 400",
            "insufficient_quota",
            "action_needed",
        ),
        (
            failed(LlmError::Model {
                code: "content_filter".into(),
                message: None,
            }),
            "protocol",
            "content_filter",
            "refused",
        ),
    ] {
        let events = Box::pin(journaled(vec![reply])).await?;
        assert_eq!(events.len(), 1, "asked once: {events:?}");
        assert_eq!(events[0]["reason"], reason);
        assert_eq!(events[0]["provider_code"], code);
        assert_eq!(events[0]["failure"], failure);
    }
    Ok(())
}
