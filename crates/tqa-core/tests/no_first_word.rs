//! CORE-E-085, CORE-E-086, CORE-E-089, CORE-E-099: a model server that is alive and writes nothing (the cut itself is
//! LLM-U-068's) is asked once more, and a step is never held by it a third time: each request may take many minutes.
mod support;
use std::{error::Error, sync::Arc, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RouteProvider, RunOutcome, Runner};
use tqa_llm::{LlmError, Registry, TimeoutKind};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_tools::ToolRegistry;
use tqa_types::{ErrorCode, Event, RouteSnapshot, ServerFrame};

const CUT: &str = "no_first_word";

fn silent() -> ProviderReply {
    ProviderReply {
        delay: Duration::ZERO,
        result: Err(LlmError::Timeout(TimeoutKind::FirstWord)),
    }
}

/// How a run ended, its requests, and why it asked again each time.
struct Did {
    outcome: RunOutcome,
    requests: usize,
    retries: Vec<String>,
    events: Vec<Event>,
    frames: Vec<ServerFrame>,
}

async fn run(h: Harness) -> Result<Did, Box<dyn Error>> {
    run_after(&[], h).await
}

async fn run_after(before: &[ServerFrame], mut h: Harness) -> Result<Did, Box<dyn Error>> {
    h.sink_with(MemorySink::new(before));
    let (provider, sink, clock) = (h.provider.clone(), h.sink.clone(), h.clock.clone());
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    // Boxed: the run's future is past clippy's large-future bound.
    let outcome = drive(
        Box::pin(Runner::new(h.deps)?.run(before, Some(turn()), cancel, shutdown)),
        &clock,
    )
    .await??;
    let events = sink.events();
    let reason = |event: &Event| match event {
        Event::ProviderRetry { reason, .. } => Some(reason.clone()),
        _ => None,
    };
    Ok(Did {
        outcome,
        requests: provider.requests().len(),
        retries: events.iter().filter_map(reason).collect(),
        events,
        frames: sink.frames(),
    })
}

fn failed(outcome: &RunOutcome) -> bool {
    matches!(outcome, RunOutcome::Failed { code: ErrorCode::ProviderError, reason } if reason == CUT)
}

// TEST: CORE-E-085
#[tokio::test]
async fn core_e_085_a_silent_server_is_asked_once_more() -> TestResult {
    let did = run(Harness::new(vec![silent(), answer()], ToolRegistry::new())?).await?;
    assert_eq!(did.outcome, RunOutcome::Completed);
    assert_eq!((did.requests, &did.retries), (2, &vec![CUT.to_owned()]));
    // The next message begins anew: the run before it counts for nothing in the same step.
    let next = Harness::new(vec![silent(), answer()], ToolRegistry::new())?;
    let did = run_after(&did.frames, next).await?;
    assert_eq!((did.outcome, did.requests), (RunOutcome::Completed, 2));
    // Nor does another trouble before it take the second request away.
    let script = vec![http(500), silent(), answer()];
    let did = run(Harness::new(script, ToolRegistry::new())?).await?;
    assert_eq!((did.outcome, did.requests), (RunOutcome::Completed, 3));
    Ok(())
}

// TEST: CORE-E-086
#[tokio::test]
async fn core_e_086_two_requests_without_a_word_end_the_run() -> TestResult {
    let script = vec![silent(), silent(), answer()];
    let did = run(Harness::new(script, ToolRegistry::new())?).await?;
    assert!(failed(&did.outcome), "{:?}", did.outcome);
    assert_eq!((did.requests, did.retries), (2, vec![CUT.to_owned()]));
    // What the page offers Try again under (WEB-U-957 reads the same file).
    let mut last = serde_json::to_value(did.events.last().ok_or("no event")?)?;
    last.as_object_mut().ok_or("no object")?.remove("run_id");
    let told: serde_json::Value = serde_json::from_str(include_str!("fixtures/silent-end.json"))?;
    assert_eq!(last, told);
    // Another trouble in between gives it no third request either.
    let script = vec![silent(), http(500), silent(), answer()];
    let did = run(Harness::new(script, ToolRegistry::new())?).await?;
    assert!(failed(&did.outcome), "{:?}", did.outcome);
    assert_eq!(did.requests, 3);
    Ok(())
}

// TEST: CORE-E-089
#[tokio::test]
async fn core_e_089_each_step_has_its_own_second_try_and_no_call_runs_twice() -> TestResult {
    let tool = fake("read_file", true, vec![output("one", 0), output("two", 0)])?;
    let read = |id| calls(&[(id, "read_file", r#"{"path":"a"}"#)]);
    let script = vec![
        silent(),
        read("01J00000000000000000000001"),
        silent(),
        read("01J00000000000000000000002"),
        silent(),
        answer(),
    ];
    let did = run(Harness::new(script, registry(&[tool])?)?).await?;
    assert_eq!(did.outcome, RunOutcome::Completed);
    assert_eq!((did.requests, did.retries.len()), (6, 3));
    let started = |event: &&Event| matches!(event, Event::ToolStart { .. });
    assert_eq!(did.events.iter().filter(started).count(), 2);
    Ok(())
}

// TEST: CORE-E-099
#[tokio::test]
async fn core_e_099_another_route_is_asked_at_once_and_at_most_twice() -> TestResult {
    for (last, completes) in [(answer as fn() -> ProviderReply, true), (silent, false)] {
        let mut h = Harness::new(vec![silent(), answer()], ToolRegistry::new())?;
        let routes = Registry::from_toml(
            "[[routes]]\nname='backup'\nprotocol='openai_chat'\nbase_url='http://localhost'\nmodel='backup-model'\nauth={kind='none'}\n",
        )?;
        let backup = Arc::new(FakeProvider::new(
            routes.get("backup").ok_or("missing route")?.clone(),
            vec![silent(), last(), answer()],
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
        let did = run(h).await?;
        assert_eq!(did.outcome == RunOutcome::Completed, completes);
        assert_eq!(failed(&did.outcome), !completes, "{:?}", did.outcome);
        // One on the task's own route, two on the other: three in all at the very most.
        assert_eq!((did.requests, backup.requests().len()), (1, 2));
        assert_eq!(did.retries, [CUT]);
    }
    Ok(())
}
