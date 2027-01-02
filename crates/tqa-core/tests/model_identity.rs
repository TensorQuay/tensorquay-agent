//! CORE-U-098: each model call's system slot ends with a line naming the called route's model and name, so the agent
//! asked which model it is needn't guess; a fallback call names the fallback's (decided on 15 Dec 2026).
mod support;
use std::{sync::Arc, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RouteProvider, RunOutcome, Runner};
use tqa_llm::{ContentPart, LlmError, Registry};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_tools::ToolRegistry;
use tqa_types::RouteSnapshot;

fn system_text(request: &tqa_llm::CompletionRequest) -> String {
    request.messages[0]
        .content
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The system slot's last line.
fn last_line(request: &tqa_llm::CompletionRequest) -> String {
    system_text(request)
        .trim_end()
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn core_u_098_the_system_slot_ends_with_the_routes_model_and_name() -> TestResult {
    let h = Harness::new(vec![answer()], ToolRegistry::new())?;
    let provider = h.provider.clone();
    let outcome = drive(
        Runner::new(h.deps)?.run(
            &[],
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    assert_eq!(outcome, RunOutcome::Completed);
    let request = &provider.requests()[0];
    let line = last_line(request);
    assert!(line.contains("`fake-model`"), "{line}");
    assert!(line.contains("`test`"), "{line}");
    assert_eq!(line, tqa_prompt::model_identity("fake-model", "test"));
    // The run's own prompt still comes first.
    assert!(system_text(request).starts_with("system slot"));
    Ok(())
}

#[tokio::test]
async fn core_u_098_a_fallback_call_names_the_fallbacks_model_and_name() -> TestResult {
    let mut h = Harness::new(
        vec![ProviderReply {
            delay: Duration::ZERO,
            result: Err(LlmError::RateLimited {
                retry_after: Some(Duration::from_secs(90)),
                message: None,
                code: None,
            }),
        }],
        ToolRegistry::new(),
    )?;
    let routes = Registry::from_toml(
        "[[routes]]\nname='backup'\nprotocol='openai_chat'\nbase_url='http://localhost'\nmodel='backup-model'\nauth={kind='none'}\n",
    )?;
    let backup = Arc::new(FakeProvider::new(
        routes.get("backup").ok_or("missing route")?.clone(),
        vec![answer()],
        Arc::new(h.sleeper.clone()),
    ));
    h.deps.fallback_routes = vec![RouteProvider {
        route: RouteSnapshot {
            name: "backup".into(),
            relay_path: "/relay/r/backup".into(),
            model: "backup-model".into(),
            ..route()
        },
        provider: backup.clone(),
    }];
    let primary = h.provider.clone();
    let outcome = drive(
        Runner::new(h.deps)?.run(
            &[],
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    assert_eq!(outcome, RunOutcome::Completed);
    assert!(last_line(&primary.requests()[0]).contains("`fake-model`"));
    let line = last_line(&backup.requests()[0]);
    assert!(line.contains("`backup-model`"), "{line}");
    assert!(line.contains("`backup`"), "{line}");
    assert_eq!(line, tqa_prompt::model_identity("backup-model", "backup"));
    assert!(!system_text(&backup.requests()[0]).contains("fake-model"));
    Ok(())
}

#[tokio::test]
async fn core_u_098_a_text_protocol_route_ends_with_the_line_too() -> TestResult {
    let mut h = Harness::new(vec![answer()], ToolRegistry::new())?;
    h.deps.route.native_tools = false;
    let provider = h.provider.clone();
    let outcome = drive(
        Runner::new(h.deps)?.run(
            &[],
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    assert_eq!(outcome, RunOutcome::Completed);
    let request = &provider.requests()[0];
    let text = system_text(request);
    // The tool-call instructions come before it: the line stays last on every route.
    let instructions = text
        .find(tqa_prompt::FALLBACK_INSTRUCTIONS)
        .ok_or("no instructions")?;
    let line = tqa_prompt::model_identity("fake-model", "test");
    assert!(text.ends_with(&line), "{text}");
    assert!(instructions < text.len() - line.len());
    Ok(())
}
