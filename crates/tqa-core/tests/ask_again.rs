//! CORE-E-054: a step has three attempts for what goes wrong on the way to the model. A reply that arrived and is asked for
//! again, because its call can't be read or because the server swallowed it, is no such attempt. When it came as the third
//! one, the step promised another and had none left, and the run ended with an internal error.
mod support;
use async_trait::async_trait;
use std::{error::Error, sync::Arc};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner};
use tqa_llm::{
    CompletionRequest, CompletionStream, ConnectionFailure, ContentPart, FinishReason, LlmError,
    ModelProvider, Route, StreamChunk, Usage,
};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_types::{CompactionSummary, ErrorCode, Event};

const CALL: &str =
    "```tool_call\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"a.rs\"}}\n```\n";
const UNREADABLE: &str = "```tool_call\n{\"name\": \"read_file\" \"arguments\": }\n```";
/// The same on a route with native calls: the call written as text, which can't be read.
const UNREADABLE_AS_TEXT: &str = "I'll read it.\n\n<function-call>\n{\n  \"name\": \"read_file\",\n  \"arguments\": {\n    \"path\": \n}\n</function-call>";

fn lost() -> ProviderReply {
    ProviderReply {
        delay: std::time::Duration::ZERO,
        result: Err(LlmError::Connection(ConnectionFailure::Refused)),
    }
}
fn text(content: &str) -> ProviderReply {
    reply(vec![
        StreamChunk::TextDelta(content.into()),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ])
}
/// The server kept the call for itself: nothing arrived, though it reports tokens.
fn swallowed() -> ProviderReply {
    reply(vec![
        StreamChunk::Finish(FinishReason::Stop),
        StreamChunk::Usage(Usage {
            prompt_tokens: 100,
            completion_tokens: 40,
            cached_tokens: None,
            reasoning_tokens: None,
        }),
    ])
}
fn native_call() -> ProviderReply {
    reply(vec![
        StreamChunk::ToolCallDelta {
            index: 0,
            id: Some("call_7".into()),
            name: Some("read_file".into()),
            arguments_delta: r#"{"path":"a.rs"}"#.into(),
        },
        usage(),
        StreamChunk::Finish(FinishReason::ToolCalls),
    ])
}

struct Run {
    outcome: RunOutcome,
    /// The attempts of the first step, as the journal names them.
    attempts: Vec<u32>,
    retries: Vec<String>,
    requests: usize,
    reads: usize,
}
async fn run(script: Vec<ProviderReply>, native: bool) -> Result<Run, Box<dyn Error>> {
    let tool = fake("read_file", true, vec![output("fn main() {}", 0)])?;
    let mut h = Harness::new(script, registry(&[Arc::clone(&tool)])?)?;
    h.deps.route.native_tools = native;
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let runner = Runner::new(h.deps)?;
    let outcome = drive(
        runner.run(
            &[],
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    assert_closed(&sink.frames())?;
    let events = sink.events();
    let attempts = events.iter().filter_map(|event| match event {
        Event::StepStarted { step: 1, attempt } => Some(*attempt),
        _ => None,
    });
    let retries = events.iter().filter_map(|event| match event {
        Event::ProviderRetry { reason, .. } => Some(reason.clone()),
        _ => None,
    });
    Ok(Run {
        outcome,
        attempts: attempts.collect(),
        retries: retries.collect(),
        requests: provider.requests().len(),
        reads: tool.calls().len(),
    })
}

// TEST: CORE-E-054
#[tokio::test]
async fn core_e_054_an_unreadable_call_after_two_lost_connections_is_asked_again() -> TestResult {
    for (native, unreadable, call) in [
        (false, UNREADABLE, text(CALL)),
        (true, UNREADABLE_AS_TEXT, native_call()),
    ] {
        let run = run(
            vec![lost(), lost(), text(unreadable), call, text("done")],
            native,
        )
        .await?;
        assert_eq!(run.outcome, RunOutcome::Completed, "native {native}");
        assert_eq!(run.attempts, [1, 2, 3, 4]);
        assert_eq!(run.retries[..2], ["io", "io"]);
        assert!(run.retries[2].starts_with("fallback_parse: "));
        assert_eq!((run.retries.len(), run.requests, run.reads), (3, 5, 1));
    }
    Ok(())
}

// TEST: CORE-E-054
#[tokio::test]
async fn core_e_054_a_swallowed_call_after_two_lost_connections_is_asked_again() -> TestResult {
    let whole = run(
        vec![lost(), lost(), swallowed(), native_call(), text("done")],
        false,
    )
    .await?;
    assert_eq!(whole.outcome, RunOutcome::Completed);
    assert_eq!(whole.attempts, [1, 2, 3, 4]);
    assert_eq!(whole.retries, ["io", "io", "native_tools withheld=0"]);
    assert_eq!(whole.reads, 1);
    // The server then refuses the declared tools: that is asked again as well, as text.
    let refused = run(
        vec![
            lost(),
            lost(),
            swallowed(),
            http(400),
            text(CALL),
            text("done"),
        ],
        false,
    )
    .await?;
    assert_eq!(refused.outcome, RunOutcome::Completed);
    assert_eq!(refused.attempts, [1, 2, 3, 4, 5]);
    assert_eq!(refused.reads, 1);
    Ok(())
}

// TEST: CORE-E-054
#[tokio::test]
async fn core_e_054_the_order_makes_no_difference() -> TestResult {
    for first in [text(UNREADABLE), swallowed()] {
        let run = run(vec![first, lost(), lost(), text("done")], false).await?;
        assert_eq!(run.outcome, RunOutcome::Completed);
        assert_eq!(run.attempts, [1, 2, 3, 4]);
    }
    Ok(())
}

// TEST: CORE-E-054
#[tokio::test]
async fn core_e_054_nothing_is_asked_without_an_end() -> TestResult {
    // A third lost connection ends the run as it always did, whatever was asked again between.
    let unreachable = RunOutcome::Failed {
        code: ErrorCode::ProviderError,
        reason: "io".into(),
    };
    for again in [text(UNREADABLE), swallowed()] {
        let run = run(vec![lost(), lost(), again, lost(), answer()], false).await?;
        assert_eq!((run.outcome, run.requests), (unreachable.clone(), 4));
    }
    // A second unreadable call too.
    let twice = run(
        vec![lost(), lost(), text(UNREADABLE), text(UNREADABLE), answer()],
        false,
    )
    .await?;
    assert!(matches!(
        twice.outcome,
        RunOutcome::Failed {
            code: ErrorCode::FallbackParse,
            ..
        }
    ));
    assert_eq!(twice.requests, 4);
    Ok(())
}

/// The text of a request's last message.
fn ending(request: &CompletionRequest) -> String {
    let parts = request
        .messages
        .last()
        .map(|message| message.content.iter());
    let texts = parts.into_iter().flatten().filter_map(|part| match part {
        ContentPart::Text(text) => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// A summary's request gets a summary, every other one the next reply of the script. On a route without native tool calls
/// no request declares tools, so it is known by its words.
struct SummaryAware {
    steps: Arc<FakeProvider>,
    summaries: Arc<FakeProvider>,
}
#[async_trait]
impl ModelProvider for SummaryAware {
    fn route(&self) -> &Route {
        self.steps.route()
    }
    async fn complete(
        &self,
        request: CompletionRequest,
        cancel: CancellationToken,
    ) -> Result<CompletionStream, LlmError> {
        let from = if ending(&request).starts_with("[Conversation to summarise") {
            &self.summaries
        } else {
            &self.steps
        };
        from.complete(request, cancel).await
    }
}

/// Seven steps that read `size` bytes each, then a step whose first reply is `bad`: whether a summary came
/// before that reply and whether one came after it, and the text that ends the request which asks again.
async fn nearly_full(
    size: usize,
    bad: ProviderReply,
) -> Result<(bool, bool, String), Box<dyn Error>> {
    const READS: usize = 7;
    let read = |step: usize| {
        text(&format!(
            "```tool_call\n{{\"name\": \"read_file\", \"arguments\": {{\"path\": \"part-{step}\"}}}}\n```\n"
        ))
    };
    let script: Vec<_> = (0..READS).map(read).chain([bad, text("done")]).collect();
    let outputs = (0..READS)
        .map(|step| output(&format!("{step}{}", "l".repeat(size)), 0))
        .collect();
    let tool = fake("read_file", true, outputs)?;
    let mut h = Harness::new(script, registry(&[tool])?)?;
    let summary = serde_json::to_string(&CompactionSummary {
        goal: "read the parts".into(),
        ..CompactionSummary::default()
    })?;
    h.deps.provider = Arc::new(SummaryAware {
        steps: h.provider.clone(),
        summaries: Arc::new(FakeProvider::new(
            h.provider.route().clone(),
            (0..4).map(|_| text(&summary)).collect(),
            Arc::new(h.sleeper.clone()),
        )),
    });
    h.deps.route.native_tools = false;
    h.deps.route.context_window = Some(16_384);
    h.deps.route.max_output = Some(1024);
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let runner = Runner::new(h.deps)?;
    let outcome = drive(
        runner.run(
            &[],
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    assert_eq!(outcome, RunOutcome::Completed, "{size} bytes");
    assert_closed(&sink.frames())?;
    let events = sink.events();
    let asked = events
        .iter()
        .position(|event| {
            matches!(
                event,
                Event::StepStarted {
                    step: 8,
                    attempt: 1
                }
            )
        })
        .ok_or("the eighth step")?;
    let summed = |events: &[Event]| {
        events
            .iter()
            .any(|event| matches!(event, Event::Compaction { .. }))
    };
    let requests = provider.requests();
    let end = ending(requests.last().ok_or("the request that asks again")?);
    Ok((summed(&events[..asked]), summed(&events[asked..]), end))
}

// TEST: CORE-E-054
#[tokio::test]
async fn core_e_054_no_summary_falls_between_a_reply_and_the_request_that_asks_again() -> TestResult
{
    // From a window with room to one that is too full, in steps smaller than the correction: somewhere the task fits and
    // the correction alone takes it over the line at which a summary is made.
    let unreadable: fn() -> ProviderReply = || text(UNREADABLE);
    for (bad, correction) in [
        (
            unreadable,
            "[The last reply could not be read as a tool call",
        ),
        (swallowed, ""),
    ] {
        let mut seen = Vec::new();
        for size in (5000..8000).step_by(25) {
            seen.push((size, nearly_full(size, bad()).await?));
        }
        let asked = |(_, (_, _, end)): &(usize, (bool, bool, String))| end.starts_with(correction);
        assert!(seen.iter().all(asked), "a correction is missing");
        let full = seen.iter().filter(|(_, (before, ..))| *before).count();
        assert!(
            (1..seen.len()).contains(&full),
            "the line was never crossed"
        );
        let between = seen.iter().filter(|(_, (_, after, _))| *after);
        let between: Vec<_> = between.map(|(size, _)| size).collect();
        assert!(between.is_empty(), "a summary came between at {between:?}");
    }
    Ok(())
}
