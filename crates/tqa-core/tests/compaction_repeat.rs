//! CTX-U-013 (repeated compaction): every compaction of a long run takes the model's summary when the summary call
//! returns a valid one. The compaction-50 demo's second compaction fell back; this reproduces its shape in core.
mod support;
use async_trait::async_trait;
use std::{sync::Arc, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner};
use tqa_llm::{
    CompletionRequest, CompletionStream, FinishReason, LlmError, ModelProvider, Route, StreamChunk,
};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_types::{CompactionSource, CompactionSummary, Event};

const WINDOW: u32 = 16_384;
const RESERVE: u32 = 1024;
const STEPS: usize = 60;

/// Summary calls (requests without tools) go to their own script, so the step script stays valid wherever the
/// compactions fall, like the fake model server's summary mode.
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
        if request.tools.is_empty() {
            self.summaries.complete(request, cancel).await
        } else {
            self.steps.complete(request, cancel).await
        }
    }
}

fn summary_reply() -> Result<ProviderReply, serde_json::Error> {
    let summary = CompactionSummary {
        goal: "audit the ledger".into(),
        done: vec!["read the earlier parts".into()],
        pending: vec!["read the remaining parts".into()],
        key_paths: vec!["ledger/".into()],
        ..CompactionSummary::default()
    };
    Ok(reply(vec![
        StreamChunk::TextDelta(serde_json::to_string(&summary)?),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ]))
}

/// A run of [`STEPS`] steps in a small window, whose first call takes `first`, run to its good end: its events, the requests of
/// its steps and those for its summaries.
async fn long_run(
    first: Duration,
    wall_clock_secs: u32,
) -> Result<(Vec<Event>, [Vec<CompletionRequest>; 2]), Box<dyn std::error::Error>> {
    let script: Vec<_> = (0..STEPS)
        .map(|step| {
            calls(&[(
                &format!("c{step}"),
                "read_file",
                &format!(r#"{{"path":"part-{step:02}"}}"#),
            )])
        })
        .chain(std::iter::once(answer()))
        .collect();
    let outputs = (0..STEPS)
        .map(|step| {
            let delay = if step == 0 { first } else { Duration::ZERO };
            let millis = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
            output(&format!("{step:04}{}", "l".repeat(2000)), millis)
        })
        .collect();
    let tool = fake("read_file", true, outputs)?;
    let mut h = Harness::new(script, registry(&[tool])?)?;
    let summaries = (0..8)
        .map(|_| summary_reply())
        .collect::<Result<Vec<_>, _>>()?;
    let summaries = Arc::new(FakeProvider::new(
        h.provider.route().clone(),
        summaries,
        Arc::new(h.sleeper.clone()),
    ));
    h.deps.provider = Arc::new(SummaryAware {
        steps: h.provider.clone(),
        summaries: summaries.clone(),
    });
    h.deps.route.context_window = Some(WINDOW);
    h.deps.route.max_output = Some(RESERVE);
    h.deps.limits.max_steps = 100;
    h.deps.limits.max_output_tokens = 1_000_000;
    h.deps.limits.wall_clock_secs = wall_clock_secs;
    let (sink, steps) = (h.sink.clone(), h.provider.clone());
    let (clock, sleeper) = (h.clock.clone(), h.sleeper.clone());
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let runner = Runner::new(h.deps)?;
    let outcome = drive_by(
        runner.run(&[], Some(turn()), cancel, shutdown),
        (&clock, &sleeper),
        |wait| wait == first,
    )
    .await??;
    assert_eq!(outcome, RunOutcome::Completed);
    Ok((sink.events(), [steps.requests(), summaries.requests()]))
}

fn summaries_of(events: &[Event]) -> Vec<CompactionSource> {
    let source = |event: &Event| match event {
        Event::Compaction { source, .. } => Some(*source),
        _ => None,
    };
    events.iter().filter_map(source).collect()
}

#[tokio::test]
async fn ctx_u_013_every_compaction_of_a_long_run_takes_a_valid_model_summary() -> TestResult {
    let (events, [_, asked]) = long_run(Duration::ZERO, 1800).await?;
    let sources = summaries_of(&events);
    assert!(
        sources.len() >= 2,
        "the run compacts more than once: {sources:?}"
    );
    assert!(
        sources
            .iter()
            .all(|source| *source == CompactionSource::Model),
        "every compaction uses the valid model summary: {sources:?}, {} summary calls",
        asked.len()
    );
    Ok(())
}

// TEST: CORE-E-073
/// The long runs are the ones that come near their time limit, and the ones that are summarised: every request after the notice
/// holds it once, however often the turn it came after went into a summary. The summary itself doesn't hear of it, or the next
/// run would read there that its time is nearly up.
#[tokio::test]
async fn core_e_073_the_notice_outlasts_every_summary_of_its_run() -> TestResult {
    let (events, [steps, asked]) = long_run(Duration::from_secs(85), 100).await?;
    assert!(summaries_of(&events).len() >= 2);
    let told = |requests: &[CompletionRequest]| -> Vec<usize> {
        let count = |request: &CompletionRequest| {
            let messages = request_value(request)["messages"].to_string();
            messages.matches("This run's time is nearly up").count()
        };
        requests.iter().map(count).collect()
    };
    let mut expected = vec![1; STEPS + 1];
    expected[0] = 0;
    assert_eq!(told(&steps), expected);
    assert!(
        told(&asked).iter().all(|count| *count == 0),
        "{:?}",
        told(&asked)
    );
    Ok(())
}
