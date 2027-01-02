//! CORE-U-060 (the compact half): a named engine's `compact` runs compaction now, even below the threshold, and the
//! engine is asked again; a second `compact` in the step is `repeated_compact`, and one with nothing old enough to fold
//! is `compact_nothing` (ADR-0013 point 2). The `compact` decision is journaled before the compaction.
mod support;
use async_trait::async_trait;
use serde_json::json;
use std::{
    collections::VecDeque,
    error::Error,
    sync::{Arc, Mutex},
};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{
    Decision, DecisionEngine, EngineFailure, ModelDecides, ModelResponse, PlannedAction, RunState,
    Runner, UserTurn,
};
use tqa_llm::{FinishReason, StreamChunk};
use tqa_testkit::ProviderReply;
use tqa_tools::ToolRegistry;
use tqa_types::{
    CompactionSummary, DecisionChoice, DecisionFallbackReason, DecisionPoint, Event,
    FinishReason as WireFinish, ServerFrame, ToolStatus,
};

/// An engine with a name that gives its answers in order, then answers as the model would.
struct Sequence {
    answers: Mutex<VecDeque<Decision>>,
    asked: Mutex<u32>,
}
impl Sequence {
    fn new(answers: Vec<Decision>) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers.into()),
            asked: Mutex::new(0),
        })
    }
    fn asked(&self) -> u32 {
        self.asked.lock().map_or(0, |asked| *asked)
    }
}
#[async_trait]
impl DecisionEngine for Sequence {
    fn name(&self) -> Option<&str> {
        Some("router")
    }
    async fn before_step(&self, state: &RunState) -> Result<Decision, EngineFailure> {
        if let Ok(mut asked) = self.asked.lock() {
            *asked += 1;
        }
        let next = self
            .answers
            .lock()
            .ok()
            .and_then(|mut answers| answers.pop_front());
        match next {
            Some(decision) => Ok(decision),
            None => ModelDecides.before_step(state).await,
        }
    }
    async fn after_response(
        &self,
        state: &RunState,
        response: &ModelResponse,
    ) -> Result<Vec<PlannedAction>, EngineFailure> {
        ModelDecides.after_response(state, response).await
    }
}

/// One completed earlier run: a user message, a tool step with a result, and an answer step.
fn completed_run(index: usize, seq: usize) -> Result<Vec<Event>, Box<dyn Error>> {
    let run_id: tqa_types::RunId = format!("r-{seq}").parse()?;
    let call_id: tqa_types::ToolCallId = format!("c{index}").parse()?;
    Ok(vec![
        Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: format!("request {index}"),
            attachments: vec![],
        },
        Event::RunStarted {
            run_id: run_id.clone(),
        },
        Event::StepStarted {
            step: 1,
            attempt: 1,
        },
        Event::ToolCall {
            call_id: call_id.clone(),
            name: "read_file".into(),
            arguments: json!({"path": format!("src/{index}.rs")}),
        },
        Event::ModelCompleted {
            step: 1,
            attempt: 1,
            finish_reason: WireFinish::ToolCalls,
        },
        Event::ToolResult {
            call_id,
            status: ToolStatus::Ok,
            content: format!("result {index}"),
            target: None,
            evidence: None,
        },
        Event::StepCompleted {
            step: 1,
            duration_ms: 0,
        },
        Event::StepStarted {
            step: 2,
            attempt: 1,
        },
        Event::TextDelta {
            text: format!("answer {index}"),
        },
        Event::ModelCompleted {
            step: 2,
            attempt: 1,
            finish_reason: WireFinish::Stop,
        },
        Event::StepCompleted {
            step: 2,
            duration_ms: 0,
        },
        Event::RunCompleted { run_id },
    ])
}
fn earlier_runs(runs: usize) -> Result<Vec<ServerFrame>, Box<dyn Error>> {
    let mut events = Vec::new();
    for index in 1..=runs {
        let seq = events.len() + 1;
        events.extend(completed_run(index, seq)?);
    }
    history(events)
}
fn summary_reply() -> Result<ProviderReply, Box<dyn Error>> {
    let summary = CompactionSummary {
        goal: "answer the requests".into(),
        ..CompactionSummary::default()
    };
    Ok(reply(vec![
        StreamChunk::TextDelta(serde_json::to_string(&summary)?),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ]))
}
async fn run(
    script: Vec<ProviderReply>,
    earlier: &[ServerFrame],
    engine: Arc<Sequence>,
) -> Result<(Vec<Event>, usize), Box<dyn Error>> {
    let mut h = Harness::new(script, ToolRegistry::new())?;
    h.sink_with(MemorySink::new(earlier));
    h.deps.decision = engine;
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let turn = UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: "the current request".into(),
        attachments: vec![],
    };
    Runner::new(h.deps)?
        .run(
            earlier,
            Some(turn),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    Ok((sink.events(), provider.requests().len()))
}
fn engine_events(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Decision {
                choice: DecisionChoice::Compact,
                ..
            } => Some("compact".into()),
            Event::Decision {
                choice: DecisionChoice::CallModel { .. },
                ..
            } => Some("call_model".into()),
            Event::Compaction { .. } => Some("compaction".into()),
            Event::DecisionFallback { reason, point, .. } => {
                assert_eq!(*point, DecisionPoint::BeforeStep);
                Some(format!("fallback {reason:?}"))
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn core_u_060_a_compact_runs_compaction_now_and_asks_again() -> TestResult {
    let engine = Sequence::new(vec![
        Decision::Compact,
        Decision::CallModel {
            route: "test".into(),
            tool_subset: vec![],
        },
    ]);
    let earlier = earlier_runs(20)?;
    let (events, requests) =
        run(vec![summary_reply()?, answer()], &earlier, engine.clone()).await?;
    assert_eq!(
        engine_events(&events),
        ["compact", "compaction", "call_model"],
        "journaled before the compaction, then asked again"
    );
    assert_eq!(engine.asked(), 2);
    assert_eq!(requests, 2, "the summary and the step");
    assert!(matches!(events.last(), Some(Event::RunCompleted { .. })));
    Ok(())
}

#[tokio::test]
async fn core_u_060_a_second_compact_in_a_step_falls_back() -> TestResult {
    let engine = Sequence::new(vec![Decision::Compact, Decision::Compact]);
    let earlier = earlier_runs(20)?;
    let (events, _) = run(vec![summary_reply()?, answer()], &earlier, engine).await?;
    assert_eq!(
        engine_events(&events),
        [
            "compact".to_owned(),
            "compaction".to_owned(),
            format!("fallback {:?}", DecisionFallbackReason::RepeatedCompact),
        ]
    );
    assert!(matches!(events.last(), Some(Event::RunCompleted { .. })));
    Ok(())
}

#[tokio::test]
async fn core_u_060_a_compact_with_nothing_to_fold_falls_back() -> TestResult {
    let engine = Sequence::new(vec![Decision::Compact]);
    let earlier = earlier_runs(1)?;
    let (events, requests) = run(vec![answer()], &earlier, engine).await?;
    assert_eq!(
        engine_events(&events),
        [format!(
            "fallback {:?}",
            DecisionFallbackReason::CompactNothing
        )]
    );
    assert_eq!(requests, 1, "no summary call");
    assert!(matches!(events.last(), Some(Event::RunCompleted { .. })));
    Ok(())
}

/// A long first message whose own run made a summary: five turns stand behind it, with the next message six, as many as a
/// summary keeps. `through` is where that summary ends.
fn summarised_in_its_first_run() -> Result<(Vec<Event>, tqa_types::Seq), Box<dyn Error>> {
    let run_id: tqa_types::RunId = "r-1".parse()?;
    let mut events = completed_run(1, 1)?;
    events.truncate(2);
    if let Some(Event::MessageUser { text, .. }) = events.first_mut() {
        *text = "m".repeat(9 * 1024);
    }
    let mut ends = None;
    for step in 1..=7_u32 {
        if step == 7 {
            let plan = tqa_context::plan_compaction_keeping(&history(events.clone())?, 4)?
                .ok_or("nothing to fold")?;
            ends = Some(plan.through_seq);
            events.push(Event::Compaction {
                through_seq: plan.through_seq,
                source: tqa_types::CompactionSource::Fallback,
                version: tqa_types::COMPACTION_VERSION,
                first_message_filed: plan.files_first_message(),
                summary: plan.fallback,
            });
        }
        let call_id: tqa_types::ToolCallId = format!("r-1-{step}").parse()?;
        events.extend([
            Event::StepStarted { step, attempt: 1 },
            Event::ToolCall {
                call_id: call_id.clone(),
                name: "read_file".into(),
                arguments: json!({"path": format!("{step}.md")}),
            },
            Event::ModelCompleted {
                step,
                attempt: 1,
                finish_reason: WireFinish::ToolCalls,
            },
            Event::ToolResult {
                call_id,
                status: ToolStatus::Ok,
                content: format!("result {step}"),
                target: None,
                evidence: None,
            },
            Event::StepCompleted {
                step,
                duration_ms: 0,
            },
        ]);
    }
    events.push(Event::RunCompleted { run_id });
    Ok((events, ends.ok_or("no summary")?))
}

// TEST: CORE-E-052
/// An engine asks to compact when only the long first message is due: there is nothing to fold, and the task goes on.
#[tokio::test]
async fn core_e_052_a_compact_never_ends_where_the_last_one_ended() -> TestResult {
    let (events, _) = summarised_in_its_first_run()?;
    let earlier = history(events)?;
    let engine = Sequence::new(vec![Decision::Compact]);
    let script = vec![summary_reply()?, answer(), answer()];
    let first = run(script, &earlier, engine).await;
    let said = first
        .as_ref()
        .map_or_else(ToString::to_string, |(events, _)| {
            engine_events(&events[earlier.len()..]).join(", ")
        });
    assert_eq!(said, "fallback CompactNothing");
    Ok(())
}

// TEST: CORE-E-053
/// A task that already holds such a summary, as 18.6.3 could journal it, is answered.
#[tokio::test]
async fn core_e_053_a_task_with_two_summaries_that_end_alike_goes_on() -> TestResult {
    let (mut events, through_seq) = summarised_in_its_first_run()?;
    let next = events.len() + 1;
    let mut second = completed_run(2, next)?;
    second.insert(
        2,
        Event::Compaction {
            through_seq,
            source: tqa_types::CompactionSource::Model,
            version: tqa_types::COMPACTION_VERSION,
            first_message_filed: true,
            summary: CompactionSummary::default(),
        },
    );
    // As that run ended: with an error, right behind the summary.
    second.truncate(3);
    second.push(Event::RunFailed {
        provider_code: None,
        run_id: format!("r-{next}").parse()?,
        code: tqa_types::ErrorCode::Internal,
        reason: "stopped".into(),
        provider_message: None,
        too_long: None,
        failure: None,
    });
    events.extend(second);
    let earlier = history(events)?;
    let (events, _) = run(vec![answer()], &earlier, Sequence::new(vec![])).await?;
    assert!(matches!(events.last(), Some(Event::RunCompleted { .. })));
    Ok(())
}

/// CORE-E-087: the silence of a summary's server sends the step away from that server's route alone. An engine that has
/// chosen another route since keeps its choice, and one that comes back to the first route later does too. The silence isn't
/// counted against the route it chose either: the last one still gets its own two requests (CORE-E-100).
// TEST: CORE-E-087
#[tokio::test]
async fn core_e_087_a_silent_summary_moves_no_step_off_another_route() -> TestResult {
    let call = |route: &str| Decision::CallModel {
        route: route.into(),
        tool_subset: vec!["read_file".into()],
    };
    let silent = || ProviderReply {
        delay: std::time::Duration::ZERO,
        result: Err(tqa_llm::LlmError::Timeout(tqa_llm::TimeoutKind::FirstWord)),
    };
    let work = || calls(&[("01J00000000000000000000001", "read_file", r#"{"path":"a"}"#)]);
    let (there, back) = (vec![call("second")], vec![call("second"), call("test")]);
    let last = vec![call("third")];
    for (choices, own, [second, third], asked) in [
        (
            there,
            vec![silent()],
            [vec![answer()], vec![answer()]],
            [1, 1, 0],
        ),
        (
            back,
            vec![silent(), answer()],
            [vec![work(), answer()], vec![answer()]],
            [2, 1, 0],
        ),
        (
            last,
            vec![silent()],
            [vec![answer()], vec![silent(), answer()]],
            [1, 0, 2],
        ),
    ] {
        let tool = fake("read_file", true, vec![output("one", 0)])?;
        let mut h = Harness::new(own, registry(&[tool])?)?;
        let mut providers = vec![h.provider.clone()];
        for (name, script) in [("second", second), ("third", third)] {
            let routes = tqa_llm::Registry::from_toml(&format!(
                "[[routes]]\nname='{name}'\nprotocol='openai_chat'\nbase_url='http://localhost'\nmodel='{name}-model'\nauth={{kind='none'}}\n",
            ))?;
            let provider = Arc::new(tqa_testkit::FakeProvider::new(
                routes.get(name).ok_or("missing route")?.clone(),
                script,
                Arc::new(h.sleeper.clone()),
            ));
            h.deps.fallback_routes.push(tqa_core::RouteProvider {
                route: tqa_types::RouteSnapshot {
                    name: name.into(),
                    relay_path: format!("/relay/r/{name}"),
                    model: format!("{name}-model"),
                    ..route()
                },
                provider: provider.clone(),
            });
            providers.push(provider);
        }
        let earlier = earlier_runs(20)?;
        h.sink_with(MemorySink::new(&earlier));
        h.deps.decision = Sequence::new([vec![Decision::Compact], choices].concat());
        let (sink, clock) = (h.sink.clone(), h.clock.clone());
        let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
        let runner = Runner::new(h.deps)?;
        drive(
            Box::pin(runner.run(&earlier, Some(turn()), cancel, shutdown)),
            &clock,
        )
        .await??;
        let events = sink.events();
        assert!(matches!(events.last(), Some(Event::RunCompleted { .. })));
        let requests: Vec<_> = providers.iter().map(|one| one.requests().len()).collect();
        assert_eq!(requests, asked);
        let moved = |event: &Event| matches!(event, Event::RouteFallback { .. });
        assert!(!events.iter().any(moved), "nobody moved the step");
    }
    Ok(())
}
