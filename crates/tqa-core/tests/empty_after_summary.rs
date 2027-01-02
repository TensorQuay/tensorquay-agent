//! CORE-E-081: work that a summary has replaced in the middle of the run is work all the same, in the process that did it and in
//! one that begins with the shortened history.
mod support;
use async_trait::async_trait;
use std::sync::Arc;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, UserTurn};
use tqa_llm::{
    CompletionRequest, CompletionStream, FinishReason, LlmError, ModelProvider, Route, StreamChunk,
};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_types::{CompactionSummary, Event, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Summary calls, which offer no tools, go to their own script: the steps' stays valid wherever a summary falls.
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
    ) -> std::result::Result<CompletionStream, LlmError> {
        let asked = if request.tools.is_empty() {
            &self.summaries
        } else {
            &self.steps
        };
        asked.complete(request, cancel).await
    }
}

fn silent() -> ProviderReply {
    reply(vec![usage(), StreamChunk::Finish(FinishReason::Stop)])
}

fn summary() -> Result<ProviderReply> {
    let summary = CompactionSummary {
        goal: "audit the ledger".into(),
        done: vec!["read the earlier parts".into()],
        ..CompactionSummary::default()
    };
    Ok(reply(vec![
        StreamChunk::TextDelta(serde_json::to_string(&summary)?),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ]))
}

/// Plays `steps` reads and then `end`, in a window that asks for a summary now and then.
async fn ran(
    before: &[ServerFrame],
    turn: Option<UserTurn>,
    steps: usize,
    end: Vec<ProviderReply>,
) -> Result<(RunOutcome, Vec<ServerFrame>, usize)> {
    let read = |step: usize| {
        let path = format!(r#"{{"path":"part-{step:02}"}}"#);
        calls(&[(&format!("c{step}"), "read_file", &path)])
    };
    let script = (0..steps).map(read).chain(end).collect();
    let part = |step: usize| output(&format!("{step:04}{}", "l".repeat(2000)), 0);
    let tool = fake("read_file", true, (0..steps).map(part).collect())?;
    let mut h = Harness::new(script, registry(&[tool])?)?;
    h.sink_with(MemorySink::new(before));
    let summaries = (0..4).map(|_| summary()).collect::<Result<Vec<_>>>()?;
    h.deps.provider = Arc::new(SummaryAware {
        steps: h.provider.clone(),
        summaries: Arc::new(FakeProvider::new(
            h.provider.route().clone(),
            summaries,
            Arc::new(h.sleeper.clone()),
        )),
    });
    h.deps.route.context_window = Some(16_384);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_steps = 100;
    h.deps.limits.max_output_tokens = 1_000_000;
    let (sink, provider, clock) = (h.sink.clone(), h.provider.clone(), h.clock.clone());
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let runner = Runner::new(h.deps)?;
    let outcome = drive(runner.run(before, turn, cancel, shutdown), &clock).await??;
    Ok((outcome, sink.frames(), provider.requests().len()))
}

fn last(frames: &[ServerFrame], wanted: fn(&Event) -> bool) -> Option<usize> {
    frames
        .iter()
        .rposition(|frame| matches!(frame, ServerFrame::Event { event, .. } if wanted(event)))
}

// TEST: CORE-E-081
#[tokio::test]
async fn core_e_081_work_a_summary_replaced_is_work_all_the_same() -> TestResult {
    // The shortest run whose summary comes after its last call: what follows it is silence alone.
    let (_, earlier, _) = ran(&[], Some(turn()), 0, vec![answer()]).await?;
    for steps in 5..40 {
        let silence = vec![silent(), silent()];
        let (outcome, frames, _) = ran(&earlier, Some(turn()), steps, silence).await?;
        assert_eq!(outcome, RunOutcome::Completed, "{steps} steps");
        let made = last(&frames, |event| matches!(event, Event::Compaction { .. }));
        let worked = last(&frames, |event| matches!(event, Event::ToolResult { .. }));
        if made < worked {
            continue;
        }
        // The process went after the notice; the next one gets the history from that summary on.
        let asked = last(&frames, |event| {
            matches!(event, Event::ProviderRetry { .. })
        });
        let whole = &frames[..=asked.ok_or("never asked")?];
        let short = tqa_context::from_summary(whole).ok_or("not cut")?;
        assert!(short.len() < whole.len());
        let (outcome, _, requests) = ran(&short, None, 0, vec![silent()]).await?;
        assert_eq!((outcome, requests), (RunOutcome::Completed, 1));
        return Ok(());
    }
    Err("no summary came after the last call".into())
}
