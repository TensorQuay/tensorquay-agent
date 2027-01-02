//! CORE-E-100: a run whose time ends after its model server wrote nothing for half of it says so, not that the work took too
//! long. On a local route two silent requests of fifteen minutes are the whole run, so the second never came to its own end.
//! A shorter wait proves nothing, nor does one that no request was cut for: a model that thinks out of sight sends no sign of it.
mod support;
use std::{error::Error, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner};
use tqa_llm::{LlmError, StreamChunk, TimeoutKind};
use tqa_testkit::{ProviderChunk, ProviderReply};
use tqa_types::{ErrorCode, Event, ServerFrame};

/// A run of thirty minutes, played ten times as fast: a minute is six seconds.
const LIMIT: u32 = 180;
/// `count` such minutes, and a little: never what is left of the limit, which is waited for too.
const fn minutes(count: u64) -> Duration {
    Duration::from_millis(count * 6000 + 3)
}
/// Longer than any run here.
const HANGS: Duration = minutes(40);

/// A request that brings `pieces`, each after its time.
fn brings(pieces: Vec<(Duration, Result<StreamChunk, LlmError>)>) -> ProviderReply {
    let pieces = pieces
        .into_iter()
        .map(|(delay, result)| ProviderChunk { delay, result });
    ProviderReply {
        delay: Duration::ZERO,
        result: Ok(pieces.collect()),
    }
}

/// A request that brings `first` at once and then hangs.
fn hangs_after(first: Vec<StreamChunk>) -> ProviderReply {
    let late = Ok(StreamChunk::TextDelta("too late".into()));
    let first = first.into_iter().map(|chunk| (Duration::ZERO, Ok(chunk)));
    brings(first.chain([(HANGS, late)]).collect())
}

/// One that brings nothing at all, as a silent server does, and a model that thinks out of sight.
fn hangs() -> ProviderReply {
    hangs_after(vec![])
}

/// One that the model connection cuts after so many minutes without a word.
fn cut_after(count: u64) -> ProviderReply {
    let cut = Err(LlmError::Timeout(TimeoutKind::FirstWord));
    brings(vec![(minutes(count), cut)])
}

/// A step of work: after so many minutes the model calls a tool.
fn works(count: u64, call: &str) -> ProviderReply {
    let mut reply = calls(&[(call, "read_file", r#"{"path":"a"}"#)]);
    reply.delay = minutes(count);
    reply
}
const ONE: &str = "01J00000000000000000000001";

type Ran = Result<(RunOutcome, Vec<ServerFrame>), Box<dyn Error>>;

async fn run(script: Vec<ProviderReply>, before: &[ServerFrame]) -> Ran {
    run_within(LIMIT, script, before).await
}

async fn run_within(limit: u32, script: Vec<ProviderReply>, before: &[ServerFrame]) -> Ran {
    let tool = fake("read_file", true, vec![output("one", 0), output("two", 0)])?;
    let mut h = Harness::new(script, registry(&[tool])?)?;
    h.deps.limits.wall_clock_secs = limit;
    h.deps.route.context_window = Some(8192);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(before));
    let (sink, clock, sleeper) = (h.sink.clone(), h.clock.clone(), h.sleeper.clone());
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    // The script's waits, all some minutes and three milliseconds, and the second or two before another try.
    let ours = |wait: Duration| wait.as_secs() < 3 || (1..=40).any(|count| wait == minutes(count));
    let outcome = drive_by(
        Box::pin(Runner::new(h.deps)?.run(before, Some(turn()), cancel, shutdown)),
        (&clock, &sleeper),
        ours,
    )
    .await??;
    Ok((outcome, sink.frames()))
}

fn silent(outcome: &RunOutcome) -> bool {
    matches!(outcome, RunOutcome::Failed { code: ErrorCode::ProviderError, reason } if reason == "no_first_word")
}

fn out_of_time(outcome: &RunOutcome) -> bool {
    matches!(outcome, RunOutcome::Failed { code: ErrorCode::Budget, reason } if reason == "budget.wall_clock")
}

// TEST: CORE-E-100
#[tokio::test]
async fn core_e_100_half_a_run_without_a_word_is_the_servers_silence() -> TestResult {
    for (case, script) in [
        (
            "signs of life only, after the cut",
            vec![
                cut_after(15),
                hangs_after(vec![
                    StreamChunk::Withheld,
                    StreamChunk::TextDelta(String::new()),
                    StreamChunk::ReasoningDelta(String::new()),
                ]),
            ],
        ),
        (
            "a local route: 15 and nearly 15",
            vec![cut_after(15), hangs()],
        ),
        (
            "a remote one: 11 and 8",
            vec![works(11, ONE), cut_after(11), hangs()],
        ),
        (
            "just over half: 11 and 5",
            vec![works(14, ONE), cut_after(11), hangs()],
        ),
    ] {
        let (outcome, frames) = run(script, &[]).await?;
        assert!(silent(&outcome), "{case}: {outcome:?}");
        // What the page offers Try again under, the same as after two requests of full length (CORE-E-086).
        let Some(ServerFrame::Event { event, .. }) = frames.last() else {
            return Err("no end".into());
        };
        let mut last = serde_json::to_value(event)?;
        last.as_object_mut().ok_or("no object")?.remove("run_id");
        let told: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/silent-end.json"))?;
        assert_eq!(last, told, "{case}");
    }
    Ok(())
}

// TEST: CORE-E-100
#[tokio::test]
async fn core_e_100_the_next_run_has_its_whole_time_and_counts_anew() -> TestResult {
    let (outcome, frames) = run(vec![cut_after(15), hangs()], &[]).await?;
    assert!(silent(&outcome), "{outcome:?}");
    let mut late = answer();
    late.delay = minutes(25);
    let (outcome, after) = run(vec![late], &frames).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let end = tqa_context::resume_point(&after)?;
    assert!(matches!(end, tqa_context::ResumePoint::Idle { dangling } if dangling.is_empty()));
    let (outcome, _) = run(vec![works(16, ONE), cut_after(11), hangs()], &frames).await?;
    assert!(out_of_time(&outcome), "{outcome:?}");
    Ok(())
}

// TEST: CORE-E-100
#[tokio::test]
async fn core_e_100_less_than_half_or_a_model_that_has_begun_ran_out_of_time() -> TestResult {
    let call = StreamChunk::ToolCallDelta {
        index: 0,
        id: None,
        name: Some("shell".into()),
        arguments_delta: String::new(),
    };
    let thought = StreamChunk::ReasoningDelta("Hm".into());
    let text = StreamChunk::TextDelta("Here".into());
    for (case, script) in [
        (
            "thinking out of sight for 2 minutes",
            vec![works(28, ONE), hangs()],
        ),
        ("the same for 9", vec![works(21, ONE), hangs()]),
        ("a whole run, but never cut for it", vec![hangs()]),
        (
            "a remote route: 11 and 3",
            vec![works(16, ONE), cut_after(11), hangs()],
        ),
        (
            "a word between two waits",
            vec![cut_after(11), works(8, ONE), hangs()],
        ),
        (
            "a call the connection holds back until it is whole",
            vec![cut_after(15), hangs_after(vec![StreamChunk::Begun])],
        ),
        (
            "thinking in sight",
            vec![cut_after(15), hangs_after(vec![thought])],
        ),
        ("text", vec![cut_after(15), hangs_after(vec![text])]),
        (
            "a call in sight",
            vec![cut_after(15), hangs_after(vec![call])],
        ),
    ] {
        let (outcome, frames) = run(script, &[]).await?;
        assert!(out_of_time(&outcome), "{case}: {outcome:?}");
        let words = frames.iter().any(|frame| {
            matches!(
                frame,
                ServerFrame::Event {
                    event: Event::RunFailed {
                        provider_message: Some(_),
                        ..
                    },
                    ..
                }
            )
        });
        assert!(!words, "{case}");
    }
    Ok(())
}

/// An agent's own limit may be shorter than the time a model has for its first word. Ten minutes, four of them work: a model that
/// thinks out of sight for the other six was never cut, so its server isn't to blame.
// TEST: CORE-E-100
#[tokio::test]
async fn core_e_100_a_short_limit_blames_no_server_that_was_never_cut() -> TestResult {
    let (outcome, _) = run_within(LIMIT / 3, vec![works(4, ONE), hangs()], &[]).await?;
    assert!(out_of_time(&outcome), "{outcome:?}");
    Ok(())
}

/// Enough earlier turns that the run asks for a summary before its first step.
fn long_history() -> Result<Vec<ServerFrame>, Box<dyn Error>> {
    turns_of(1100)
}

/// Twenty turns, each message so many bytes and a little.
fn turns_of(bytes: usize) -> Result<Vec<ServerFrame>, Box<dyn Error>> {
    let mut events = Vec::new();
    for turn in 1..=20 {
        let run_id: tqa_types::RunId = format!("r-{turn}").parse()?;
        events.extend([
            Event::MessageUser {
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: None,
                text: format!("request {turn} {}", "x".repeat(bytes)),
                attachments: vec![],
            },
            Event::RunStarted {
                run_id: run_id.clone(),
            },
            Event::StepStarted {
                step: 1,
                attempt: 1,
            },
            Event::TextDelta {
                text: format!("answer {turn}"),
            },
            Event::ModelCompleted {
                step: 1,
                attempt: 1,
                finish_reason: tqa_types::FinishReason::Stop,
            },
            Event::StepCompleted {
                step: 1,
                duration_ms: 0,
            },
            Event::RunCompleted { run_id },
        ]);
    }
    history(events)
}

/// A summary's request counts too, cut before the step's own.
// TEST: CORE-E-100
#[tokio::test]
async fn core_e_100_a_summary_without_a_word_counts_too() -> TestResult {
    let thought = || hangs_after(vec![StreamChunk::ReasoningDelta("Hm".into())]);
    for (case, script, unheard, steps) in [
        ("15 and nearly 15", vec![cut_after(15), hangs()], true, 21),
        ("on its way, never cut", vec![hangs()], false, 20),
        ("thinking in it", vec![thought()], false, 20),
        (
            "thinking after it",
            vec![cut_after(15), thought()],
            false,
            21,
        ),
    ] {
        let (outcome, frames) = run(script, &long_history()?).await?;
        assert_eq!(
            (silent(&outcome), out_of_time(&outcome)),
            (unheard, !unheard),
            "{case}: {outcome:?}"
        );
        // The twenty earlier turns', and the run's own step once it began.
        let step = |frame: &&ServerFrame| {
            matches!(
                frame,
                ServerFrame::Event {
                    event: Event::StepStarted { .. },
                    ..
                }
            )
        };
        assert_eq!(frames.iter().filter(step).count(), steps, "{case}");
    }
    Ok(())
}

/// Without another route a summary's silence is the first of the two requests such a server gets: the step's first silent one
/// is its last, and the run ends after 22 minutes with the right words. A word in between, and the next step has two again.
// TEST: CORE-E-100
#[tokio::test]
async fn core_e_100_a_silent_summary_is_the_first_of_two_requests() -> TestResult {
    let earlier = long_history()?;
    let script = vec![cut_after(11), cut_after(11), answer()];
    let (outcome, frames) = run(script, &earlier).await?;
    assert!(silent(&outcome), "{outcome:?}");
    let retried = |frame: &ServerFrame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::ProviderRetry { .. },
                ..
            }
        )
    };
    assert!(!frames.iter().any(retried), "the step was asked once");
    let script = vec![cut_after(5), works(1, ONE), cut_after(5), answer()];
    let (outcome, frames) = run(script, &earlier).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(frames.iter().filter(|frame| retried(frame)).count(), 1);
    Ok(())
}

/// A summary's request on its way counts as well: the step's first request was cut, and the next one refused for its length.
// TEST: CORE-E-100
#[tokio::test]
async fn core_e_100_a_summary_on_its_way_after_a_cut_counts_too() -> TestResult {
    let refused = ProviderReply {
        delay: Duration::ZERO,
        result: Err(LlmError::Http {
            status: 400,
            body_excerpt: "maximum context length is 8192 tokens, but the request has 20000".into(),
        }),
    };
    let (outcome, frames) = run(vec![cut_after(11), refused, hangs()], &turns_of(300)?).await?;
    assert!(silent(&outcome), "{outcome:?}");
    let folded = |frame: &ServerFrame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::Compaction { .. },
                ..
            }
        )
    };
    assert!(!frames.iter().any(folded), "the summary was on its way");
    Ok(())
}
