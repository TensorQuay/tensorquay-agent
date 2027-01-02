//! Run-wide token accounting and active-time ceilings retain the partial response.
mod support;
use std::time::Duration;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner};
use tqa_llm::{FinishReason, LlmError, StreamChunk, Usage};
use tqa_testkit::ProviderReply;
use tqa_tools::ToolRegistry;
use tqa_types::{BudgetKind, ErrorCode, Event};

fn tokens(count: u64) -> StreamChunk {
    StreamChunk::Usage(Usage {
        prompt_tokens: 10,
        completion_tokens: count,
        cached_tokens: None,
        reasoning_tokens: None,
    })
}
fn failure(reason: &str) -> RunOutcome {
    RunOutcome::Failed {
        code: ErrorCode::Budget,
        reason: reason.into(),
    }
}
fn warnings(events: &[Event]) -> Vec<(u64, u64)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::BudgetWarning {
                budget: BudgetKind::OutputTokens,
                used,
                limit,
            } => Some((*used, *limit)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn core_e_008_final_answer_at_the_exact_token_ceiling_succeeds() -> TestResult {
    for limit in [4, 5, 6] {
        let mut h = Harness::new(vec![answer()], ToolRegistry::new())?;
        h.deps.limits.max_output_tokens = limit;
        let outcome = Runner::new(h.deps)?
            .run(
                &[],
                Some(turn()),
                CancellationToken::new(),
                CancellationToken::new(),
            )
            .await?;
        assert_eq!(
            outcome,
            if limit == 4 {
                failure("budget.output_tokens")
            } else {
                RunOutcome::Completed
            }
        );
        assert_eq!(
            h.provider.requests()[0].max_output,
            Some(u32::try_from(limit)?)
        );
        assert_eq!(h.provider.requests().len(), 1);
        assert_eq!(warnings(&h.sink.events()), vec![(5, limit)]);
        assert!(h.sink.events().contains(&Event::TextDelta {
            text: "answer".into()
        }));
        assert_closed(&h.sink.frames())?;
    }
    Ok(())
}

#[tokio::test]
async fn core_e_008_missing_usage_stops_a_long_stream_with_an_explicit_estimate() -> TestResult {
    for chunk in [
        StreamChunk::TextDelta("x".repeat(40)),
        StreamChunk::ReasoningDelta("x".repeat(40)),
        StreamChunk::ToolCallDelta {
            index: 0,
            id: Some("call".into()),
            name: Some("read_file".into()),
            arguments_delta: "x".repeat(40),
        },
    ] {
        let mut h = Harness::new(
            vec![reply(vec![
                StreamChunk::TextDelta("partial".into()),
                chunk,
                StreamChunk::TextDelta("must not escape".into()),
                StreamChunk::Finish(FinishReason::Stop),
            ])],
            ToolRegistry::new(),
        )?;
        h.deps.limits.max_output_tokens = 10;
        assert_eq!(
            Runner::new(h.deps)?
                .run(
                    &[],
                    Some(turn()),
                    CancellationToken::new(),
                    CancellationToken::new()
                )
                .await?,
            failure("budget.output_tokens")
        );
        let events = h.sink.events();
        assert!(events.contains(&Event::TextDelta {
            text: "partial".into()
        }));
        assert!(!events.contains(&Event::TextDelta {
            text: "must not escape".into()
        }));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::Usage { estimated: true,
            completion_tokens, .. } if *completion_tokens > 10))
        );
        assert_eq!(h.provider.active_streams(), 0);
        assert_closed(&h.sink.frames())?;
    }
    Ok(())
}

#[tokio::test]
async fn core_e_008_retried_attempts_consume_the_run_budget_even_without_provider_usage()
-> TestResult {
    for reported in [false, true] {
        let mut chunks = vec![StreamChunk::TextDelta("partial".into())];
        if reported {
            chunks.push(tokens(2));
        }
        let mut h = Harness::new(
            vec![
                reply(chunks),
                reply(vec![
                    StreamChunk::TextDelta("ok".into()),
                    tokens(3),
                    StreamChunk::Finish(FinishReason::Stop),
                ]),
            ],
            ToolRegistry::new(),
        )?;
        h.deps.limits.max_output_tokens = 5;
        let runner = Runner::new(h.deps)?;
        assert_eq!(
            drive(
                runner.run(
                    &[],
                    Some(turn()),
                    CancellationToken::new(),
                    CancellationToken::new()
                ),
                &h.clock
            )
            .await??,
            RunOutcome::Completed
        );
        assert_eq!(
            h.provider
                .requests()
                .iter()
                .map(|r| r.max_output)
                .collect::<Vec<_>>(),
            vec![Some(5), Some(3)]
        );
        let usage: Vec<_> = h
            .sink
            .events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Usage {
                    completion_tokens,
                    estimated,
                    ..
                } => Some((completion_tokens, estimated)),
                _ => None,
            })
            .collect();
        assert_eq!(usage, vec![(2, !reported), (3, false)]);
        assert_eq!(warnings(&h.sink.events()), vec![(5, 5)]);
        assert_eq!(
            tqa_context::project(&h.sink.frames())?
                .last()
                .ok_or("missing answer")?
                .text,
            "ok"
        );
    }
    Ok(())
}

#[tokio::test]
async fn core_e_008_output_after_an_early_usage_report_is_still_bounded() -> TestResult {
    let mut h = Harness::new(
        vec![reply(vec![
            tokens(0),
            StreamChunk::TextDelta("x".repeat(40)),
            StreamChunk::TextDelta("must not escape".into()),
            StreamChunk::Finish(FinishReason::Stop),
        ])],
        ToolRegistry::new(),
    )?;
    h.deps.limits.max_output_tokens = 10;
    assert_eq!(
        Runner::new(h.deps)?
            .run(
                &[],
                Some(turn()),
                CancellationToken::new(),
                CancellationToken::new()
            )
            .await?,
        failure("budget.output_tokens")
    );
    let events = h.sink.events();
    assert!(!events.contains(&Event::TextDelta {
        text: "must not escape".into()
    }));
    assert!(events.iter().any(|event| matches!(event,
        Event::Usage { estimated: true, completion_tokens, .. } if *completion_tokens > 10)));
    assert_closed(&h.sink.frames())?;
    Ok(())
}

#[tokio::test]
async fn core_e_008_resume_preserves_usage_and_does_not_repeat_the_warning() -> TestResult {
    let mut events = initial()?;
    events.extend([
        call("a")?,
        Event::Usage {
            prompt_tokens: 10,
            completion_tokens: 8,
            cached_tokens: None,
            reasoning_tokens: None,
            estimated: false,
            estimated_input: None,
            estimated_images: None,
            estimated_route: None,
        },
        model(),
        Event::ToolResult {
            call_id: "a".parse()?,
            status: tqa_types::ToolStatus::Ok,
            content: "done".into(),
            target: None,
            evidence: None,
        },
        Event::StepCompleted {
            step: 1,
            duration_ms: 0,
        },
        Event::BudgetWarning {
            budget: BudgetKind::OutputTokens,
            used: 8,
            limit: 10,
        },
    ]);
    let history = history(events)?;
    let mut h = Harness::new(
        vec![reply(vec![
            StreamChunk::TextDelta("ok".into()),
            tokens(2),
            StreamChunk::Finish(FinishReason::Stop),
        ])],
        ToolRegistry::new(),
    )?;
    h.deps.limits.max_output_tokens = 10;
    h.sink_with(MemorySink::new(&history));
    assert_eq!(
        Runner::new(h.deps)?
            .run(
                &history,
                None,
                CancellationToken::new(),
                CancellationToken::new()
            )
            .await?,
        RunOutcome::Completed
    );
    assert_eq!(h.provider.requests()[0].max_output, Some(2));
    assert_eq!(warnings(&h.sink.events()), vec![(8, 10)]);
    Ok(())
}

#[tokio::test]
async fn core_e_008_exhausted_tool_response_and_length_finish_never_start_another_step()
-> TestResult {
    let mut tool_response = calls(&[("a", "read_file", r#"{"path":"a"}"#)]);
    if let Ok(chunks) = &mut tool_response.result {
        chunks
            .iter_mut()
            .filter(|c| matches!(c.result, Ok(StreamChunk::Usage(_))))
            .for_each(|c| c.result = Ok(tokens(100)));
    }
    for script in [
        tool_response,
        reply(vec![
            StreamChunk::TextDelta("partial".into()),
            tokens(100),
            StreamChunk::Finish(FinishReason::Length),
        ]),
    ] {
        let tool = fake("read_file", true, vec![])?;
        let mut h = Harness::new(
            vec![script, answer()],
            registry(std::slice::from_ref(&tool))?,
        )?;
        h.deps.limits.max_output_tokens = 100;
        assert_eq!(
            Runner::new(h.deps)?
                .run(
                    &[],
                    Some(turn()),
                    CancellationToken::new(),
                    CancellationToken::new()
                )
                .await?,
            failure("budget.output_tokens")
        );
        assert_eq!(h.provider.requests().len(), 1);
        assert!(tool.calls().is_empty());
        assert_closed(&h.sink.frames())?;
    }
    Ok(())
}

#[tokio::test]
async fn core_e_008_wall_clock_ceiling_keeps_partial_text_and_cancels_the_stream() -> TestResult {
    let mut scripted = answer();
    if let Ok(chunks) = &mut scripted.result {
        chunks[1].delay = Duration::from_secs(2);
    }
    let mut h = Harness::new(vec![scripted], ToolRegistry::new())?;
    h.deps.limits.wall_clock_secs = 1;
    let runner = Runner::new(h.deps)?;
    assert_eq!(
        drive(
            runner.run(
                &[],
                Some(turn()),
                CancellationToken::new(),
                CancellationToken::new()
            ),
            &h.clock
        )
        .await??,
        failure("budget.wall_clock")
    );
    assert!(h.sink.events().contains(&Event::TextDelta {
        text: "final ".into()
    }));
    assert!(!h.sink.events().contains(&Event::TextDelta {
        text: "answer".into()
    }));
    assert_eq!(h.provider.active_streams(), 0);
    assert_closed(&h.sink.frames())?;
    Ok(())
}

/// The notice's first words, as the agent reads them.
const NEARLY_UP: &str = "This run's time is nearly up";

/// Most of a run's 20 s. An odd time, so that it is never what is left of the limit, which is waited for too.
const LONG: Duration = Duration::from_millis(17_003);

/// Three steps under a limit of 20 s; the first one's call takes `first`.
fn three_steps(first: Duration) -> Result<Harness, Box<dyn std::error::Error>> {
    let tool = fake(
        "read_file",
        true,
        vec![
            output("one", u64::try_from(first.as_millis())?),
            output("two", 100),
        ],
    )?;
    let mut h = Harness::new(
        vec![
            calls(&[("a", "read_file", r#"{"path":"a"}"#)]),
            calls(&[("b", "read_file", r#"{"path":"b"}"#)]),
            answer(),
        ],
        registry(&[tool])?,
    )?;
    h.deps.limits.wall_clock_secs = 20;
    Ok(h)
}

/// Runs `turn()` on `history` to its good end, the first call taking `first` of its time: how often each request to the model held the notice, and what is stored.
async fn completes(
    h: Harness,
    first: Duration,
    history: &[tqa_types::ServerFrame],
) -> Result<(Vec<usize>, Vec<tqa_types::ServerFrame>), Box<dyn std::error::Error>> {
    let Harness {
        directory,
        clock,
        sleeper,
        provider,
        deps,
        sink,
    } = h;
    // The script's waits: its calls', and a busy server's of 5 to 6.25 s.
    let ours = |wait| {
        let busy = Duration::from_secs(5)..=Duration::from_millis(6250);
        wait == first || wait == Duration::from_millis(100) || busy.contains(&wait)
    };
    let outcome = drive_by(
        Runner::new(deps)?.run(
            history,
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        (&clock, &sleeper),
        ours,
    )
    .await??;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_closed(&sink.frames()[history.len()..])?;
    let told = provider
        .requests()
        .iter()
        .map(|request| {
            request_value(request)["messages"]
                .to_string()
                .matches(NEARLY_UP)
                .count()
        })
        .collect();
    drop(directory);
    Ok((told, sink.frames()))
}

// TEST: CORE-E-073
/// At the page's own notice (80 % of the time) the agent is told once, so that it can save its work and end by itself. It
/// stays in the talk for the run's later requests, and a run that has time enough never hears of it.
#[tokio::test]
async fn core_e_073_the_agent_is_told_once_that_its_time_is_nearly_up() -> TestResult {
    let (told, frames) = completes(three_steps(LONG)?, LONG, &[]).await?;
    assert_eq!(told, [0, 1, 1]);
    let warned = frames
        .iter()
        .filter(|frame| {
            matches!(
                frame,
                tqa_types::ServerFrame::Event {
                    event: Event::BudgetWarning {
                        budget: BudgetKind::WallClock,
                        ..
                    },
                    ..
                }
            )
        })
        .count();
    assert_eq!(warned, 1, "the page's notice stays as it is");
    let half = Duration::from_millis(10_003);
    let (told, _) = completes(three_steps(half)?, half, &[]).await?;
    assert_eq!(told, [0, 0, 0], "half of the time is no reason");
    Ok(())
}

// TEST: CORE-E-073
/// A busy server is waited for inside a step. Told before the wait, the agent reads it in each request of that step; time that
/// runs up in the wait is told at the next step.
#[tokio::test]
async fn core_e_073_a_wait_for_a_busy_server_neither_loses_nor_doubles_it() -> TestResult {
    // The limit is 200 s, and each of the two waits takes five at least.
    for (first, expected) in [(170, vec![0, 1, 1, 1, 1]), (152, vec![0, 0, 0, 0, 1])] {
        let tool = fake(
            "read_file",
            true,
            vec![output("one", first * 1000), output("two", 100)],
        )?;
        let busy = || ProviderReply {
            delay: Duration::ZERO,
            result: Err(LlmError::RateLimited {
                retry_after: Some(Duration::from_secs(5)),
                message: None,
                code: None,
            }),
        };
        let mut h = Harness::new(
            vec![
                calls(&[("a", "read_file", r#"{"path":"a"}"#)]),
                busy(),
                busy(),
                calls(&[("b", "read_file", r#"{"path":"b"}"#)]),
                answer(),
            ],
            registry(&[tool])?,
        )?;
        h.deps.limits.wall_clock_secs = 200;
        let (told, _) = completes(h, Duration::from_secs(first), &[]).await?;
        assert_eq!(told, expected, "the first call took {first} s");
    }
    Ok(())
}

// TEST: CORE-E-074
/// The next run has its full time: it doesn't read the last run's notice, or it would hurry for nothing.
#[tokio::test]
async fn core_e_074_the_next_run_does_not_read_the_last_ones_notice() -> TestResult {
    let (told, frames) = completes(three_steps(LONG)?, LONG, &[]).await?;
    assert_eq!(told, [0, 1, 1]);
    let mut next = Harness::new(vec![answer()], ToolRegistry::new())?;
    next.deps.limits.wall_clock_secs = 20;
    next.sink_with(MemorySink::new(&frames));
    let (told, _) = completes(next, Duration::MAX, &frames).await?;
    assert_eq!(told, [0]);
    Ok(())
}
