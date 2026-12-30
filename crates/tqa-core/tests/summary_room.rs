//! F242 (seen on 26 Dec 2026 with a real model at a window of 16,384 and a Max output of 2,048): ten of 18 summaries were cut at
//! the output limit, since nobody told the model how much room it had; then the runtime's own summary stood in, which only
//! grew, until each message had a summary of its own. CORE-E-050: the room is named, a cut one is asked for once more, and
//! the runtime's own keeps to the same room.
mod support;
use async_trait::async_trait;
use serde_json::json;
use std::{
    error::Error,
    sync::{Arc, Mutex, PoisonError},
};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, UserTurn};
use tqa_llm::{
    CompletionRequest, CompletionStream, ContentPart, FinishReason, LlmError, ModelProvider, Route,
    StreamChunk,
};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_tools::ToolRegistry;
use tqa_types::{
    CompactionSource, CompactionSummary, Event, FinishReason as WireFinish, ToolStatus,
};

type Fallible<T> = Result<T, Box<dyn Error>>;

const MAX_OUTPUT: u32 = 2048;
/// The room in characters: 3.5 to a token, as the runtime estimates.
const ROOM: usize = MAX_OUTPUT as usize * 7 / 2;

fn text_of(request: &CompletionRequest) -> String {
    request
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(format!("{text}\n")),
            _ => None,
        })
        .collect()
}

/// A model that gives each summary's request the next of its own answers and every step the same one, so an answer that is never
/// asked for stays where it is.
struct Two {
    summaries: FakeProvider,
    steps: FakeProvider,
    requests: Mutex<Vec<CompletionRequest>>,
}

#[async_trait]
impl ModelProvider for Two {
    fn route(&self) -> &Route {
        self.steps.route()
    }
    async fn complete(
        &self,
        request: CompletionRequest,
        cancel: CancellationToken,
    ) -> Result<CompletionStream, LlmError> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        let of = if text_of(&request).starts_with("You condense the earlier part") {
            &self.summaries
        } else {
            &self.steps
        };
        of.complete(request, cancel).await
    }
}

/// The room a summary's request names: the number before "characters in all".
fn named(request: &CompletionRequest) -> Option<usize> {
    let text = text_of(request);
    let (before, _) = text.split_once(" characters in all")?;
    before.rsplit(' ').next()?.replace(',', "").parse().ok()
}

fn summary(goal: &str) -> Fallible<String> {
    Ok(serde_json::to_string(&CompactionSummary {
        goal: goal.into(),
        ..CompactionSummary::default()
    })?)
}

fn said(text: &str, finish: FinishReason) -> ProviderReply {
    reply(vec![
        StreamChunk::TextDelta(text.into()),
        usage(),
        StreamChunk::Finish(finish),
    ])
}

/// A summary that the output limit cut in its middle.
fn cut() -> ProviderReply {
    said(
        "{\"goal\":\"write the report\",\"done\":[\"part one is wri",
        FinishReason::Length,
    )
}

/// A run's message, and steps that each read about four kilobytes.
fn work(events: &mut Vec<Event>, text: &str, steps: u32) -> Fallible<()> {
    let run_id: tqa_types::RunId = format!("r-{}", events.len() + 1).parse()?;
    events.push(Event::MessageUser {
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    });
    events.push(Event::RunStarted {
        run_id: run_id.clone(),
    });
    for step in 1..=steps {
        let call_id: tqa_types::ToolCallId = format!("{run_id}-{step}").parse()?;
        events.extend([
            Event::StepStarted { step, attempt: 1 },
            Event::ToolCall {
                call_id: call_id.clone(),
                name: "read_file".into(),
                arguments: json!({"path": format!("{run_id}/{step}.md")}),
            },
            Event::ModelCompleted {
                step,
                attempt: 1,
                finish_reason: WireFinish::ToolCalls,
            },
            Event::ToolResult {
                call_id,
                status: ToolStatus::Ok,
                content: format!("{run_id}/{step} {}", "r".repeat(4000)),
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
    Ok(())
}

/// One more message on `events`, which needs a summary first; the model gives `summaries`, then an answer.
async fn next(
    events: Vec<Event>,
    text: &str,
    summaries: Vec<ProviderReply>,
) -> Fallible<(Vec<Event>, Vec<CompletionRequest>)> {
    let frames = history(events)?;
    let mut h = Harness::new(vec![], ToolRegistry::new())?;
    let of = |replies| {
        FakeProvider::new(
            h.provider.route().clone(),
            replies,
            Arc::new(h.sleeper.clone()),
        )
    };
    let provider = Arc::new(Two {
        summaries: of(summaries),
        steps: of(vec![answer()]),
        requests: Mutex::default(),
    });
    h.deps.provider = provider.clone();
    h.deps.route.context_window = Some(16_384);
    h.deps.route.max_output = Some(MAX_OUTPUT);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(&frames));
    let sink = h.sink.clone();
    // The folder lives as long as the run.
    let Harness {
        directory: _directory,
        deps,
        ..
    } = h;
    let turn = UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    };
    let outcome = Runner::new(deps)?
        .run(
            &frames,
            Some(turn),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let requests = provider
        .requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    Ok((sink.events(), requests))
}

fn last_summary(events: &[Event]) -> Fallible<(CompactionSource, CompactionSummary)> {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Compaction {
                source, summary, ..
            } => Some((*source, summary.clone())),
            _ => None,
        })
        .ok_or_else(|| "no summary".into())
}

fn full() -> Fallible<Vec<Event>> {
    let mut events = Vec::new();
    work(&mut events, "write the report", 12)?;
    Ok(events)
}

// TEST: CORE-E-050
#[tokio::test]
async fn core_e_050_the_request_names_the_room_there_is() -> TestResult {
    let good = summary("write the report")?;
    let (_, requests) = next(full()?, "go on", vec![said(&good, FinishReason::Stop)]).await?;
    assert_eq!(requests.len(), 2, "a summary, then the step");
    let room = named(&requests[0]).ok_or("no room is named")?;
    assert!(
        (ROOM / 2..=ROOM).contains(&room),
        "{room} characters for {MAX_OUTPUT} tokens"
    );
    Ok(())
}

// TEST: CORE-E-050
#[tokio::test]
async fn core_e_050_a_cut_summary_is_asked_for_once_more_and_shorter() -> TestResult {
    let good = summary("write the report, in short")?;
    let (events, requests) = next(
        full()?,
        "go on",
        vec![cut(), said(&good, FinishReason::Stop)],
    )
    .await?;
    assert_eq!(requests.len(), 3, "a summary, once more, then the step");
    let (first, second) = (named(&requests[0]), named(&requests[1]));
    assert!(
        second.is_some() && second < first,
        "it is asked to be shorter: {first:?} {second:?}"
    );
    let (source, kept) = last_summary(&events)?;
    assert_eq!(source, CompactionSource::Model);
    assert_eq!(kept.goal, "write the report, in short");
    Ok(())
}

// TEST: CORE-E-050
#[tokio::test]
async fn core_e_050_twice_cut_the_runtime_s_own_stands_in() -> TestResult {
    let (events, requests) = next(full()?, "go on", vec![cut(), cut()]).await?;
    assert_eq!(requests.len(), 3, "never a third time");
    assert_eq!(last_summary(&events)?.0, CompactionSource::Fallback);
    Ok(())
}

// TEST: CORE-E-050
/// A summary that isn't cut but can't be read isn't asked for again: that would only cost the same once more.
#[tokio::test]
async fn core_e_050_an_unreadable_one_is_not_asked_for_again() -> TestResult {
    let (events, requests) = next(
        full()?,
        "go on",
        vec![said("I am sorry, I can't do that.", FinishReason::Stop)],
    )
    .await?;
    assert_eq!(requests.len(), 2);
    assert_eq!(last_summary(&events)?.0, CompactionSource::Fallback);
    Ok(())
}

// TEST: CORE-E-050
/// Message after message with a model that never gets its summary done, each a pasted list as in the run where it was
/// seen: the runtime's own stays within the room a model's has, or no later one could ever take it up; the newest is in it,
/// and the file is still named.
#[tokio::test]
async fn core_e_050_the_runtime_s_own_does_not_only_grow() -> TestResult {
    let mut events = full()?;
    let mut sizes = Vec::new();
    for part in 0..24 {
        let text = format!(
            "message {part}: {}",
            "shelf 3 holds a box of sheets, counted twice. ".repeat(260)
        );
        let (after, _) = next(events, &text, vec![cut(), cut()]).await?;
        let (source, kept) = last_summary(&after)?;
        assert_eq!(source, CompactionSource::Fallback);
        assert!(
            kept.key_paths
                .iter()
                .any(|path| path.ends_with("history.md")),
            "the file with the rest is named"
        );
        sizes.push(serde_json::to_string(&kept)?.len());
        // The last few turns stand whole beside the summary; the newest it replaced is still in it.
        let newest = kept.done.iter().rev().find_map(|item| {
            let (_, rest) = item.split_once("message ")?;
            rest.split(':').next()?.parse::<usize>().ok()
        });
        assert!(
            part < 8 || newest.is_some_and(|newest| newest + 7 >= part),
            "after message {part} the newest summarised is {newest:?}"
        );
        events = after;
    }
    assert!(
        sizes.iter().all(|size| *size <= ROOM),
        "{sizes:?} characters, {ROOM} fit"
    );
    Ok(())
}
