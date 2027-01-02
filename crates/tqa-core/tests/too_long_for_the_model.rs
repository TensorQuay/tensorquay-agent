//! F240 (seen on 26 Dec 2026): a pasted list of 9,500 numbers is 58,815 tokens to the model's server and a third of that to
//! the byte estimate. The server refused it, and every later message of the task brought it along and was refused as
//! well. Here a server counts for itself. CORE-E-049: such a task goes on. CORE-U-109: each server's words for it.
mod support;
use async_trait::async_trait;
use std::{
    error::Error,
    sync::{Arc, Mutex, PoisonError},
};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, UserTurn};
use tqa_llm::{
    CompletionRequest, CompletionStream, ContentPart, FinishReason, LlmError, ModelProvider, Role,
    Route, StreamChunk, Usage,
};
use tqa_tools::ToolRegistry;
use tqa_types::{CompactionSummary, Event, ServerFrame};

type Fallible<T> = Result<T, Box<dyn Error>>;

const WINDOW: u32 = 32_768;
const HISTORY: &str = ".tqa/conversation/history.md";

/// What a server counts: a digit is a token, and 3.5 bytes of anything else are one.
fn tokens(text: &str) -> u32 {
    let digits = text.bytes().filter(u8::is_ascii_digit).count();
    u32::try_from(digits + (text.len() - digits) * 2 / 7).unwrap_or(u32::MAX)
}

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

fn summarises(request: &CompletionRequest) -> bool {
    request.messages.first().is_some_and(|message| {
        message.role == Role::System
            && message.content.iter().any(|part| {
                matches!(part, ContentPart::Text(text) if text.starts_with("You condense the earlier part"))
            })
    })
}

/// How a server says that a request is too long: (its own count, the window) to the error.
type Refusal = fn(u32, u32) -> LlmError;

fn http(status: u16, body: String) -> LlmError {
    LlmError::Http {
        status,
        body_excerpt: body,
    }
}

/// The server the fault was seen on.
fn seen(count: u32, window: u32) -> LlmError {
    http(
        400,
        format!(
            "{{\"error\":{{\"message\":\"{count} prompt tokens (at most {})\"}}}}",
            window - 1
        ),
    )
}

/// A model behind a server that counts for itself; it answers a summary's request with a summary and all else in words, or
/// with the calls it is given first.
struct Counting {
    route: Route,
    refusal: Refusal,
    calls: Mutex<Vec<Vec<StreamChunk>>>,
    /// Each request and whether it was refused.
    seen: Mutex<Vec<(CompletionRequest, bool)>>,
}

impl Counting {
    fn asked(&self) -> Vec<(CompletionRequest, bool)> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[async_trait]
impl ModelProvider for Counting {
    fn route(&self) -> &Route {
        &self.route
    }
    async fn complete(
        &self,
        request: CompletionRequest,
        _: CancellationToken,
    ) -> Result<CompletionStream, LlmError> {
        let count = tokens(&text_of(&request));
        let refused = count >= WINDOW;
        let summary = summarises(&request);
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((request, refused));
        if refused {
            return Err((self.refusal)(count, WINDOW));
        }
        let usage = StreamChunk::Usage(Usage {
            prompt_tokens: u64::from(count),
            completion_tokens: 20,
            cached_tokens: None,
            reasoning_tokens: None,
        });
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let chunks = if summary {
            let text = serde_json::to_string(&CompactionSummary {
                goal: "work with the list".into(),
                ..CompactionSummary::default()
            })
            .unwrap_or_default();
            vec![
                StreamChunk::TextDelta(text),
                usage,
                StreamChunk::Finish(FinishReason::Stop),
            ]
        } else if calls.is_empty() {
            vec![
                StreamChunk::TextDelta("Hello.".into()),
                usage,
                StreamChunk::Finish(FinishReason::Stop),
            ]
        } else {
            let mut chunks = calls.remove(0);
            chunks.extend([usage, StreamChunk::Finish(FinishReason::ToolCalls)]);
            chunks
        };
        drop(calls);
        Ok(Box::pin(futures::stream::iter(chunks.into_iter().map(Ok))))
    }
}

/// One run: its outcome, its journal, what the server was asked, and the history file.
struct Ran {
    outcome: RunOutcome,
    frames: Vec<ServerFrame>,
    asked: Vec<(CompletionRequest, bool)>,
    filed: String,
}

impl Ran {
    fn refused(&self) -> usize {
        self.asked.iter().filter(|(_, refused)| *refused).count()
    }
    fn answered(&self) -> bool {
        self.outcome == RunOutcome::Completed
    }
    /// The step's last request.
    fn given(&self) -> String {
        self.asked
            .iter()
            .rev()
            .find(|(request, _)| !summarises(request))
            .map(|(request, _)| text_of(request))
            .unwrap_or_default()
    }
    /// How the run failed, as it is written.
    fn failure(&self) -> Option<serde_json::Value> {
        self.frames.iter().rev().find_map(|frame| match frame {
            ServerFrame::Event {
                event: event @ Event::RunFailed { .. },
                ..
            } => serde_json::to_value(event).ok(),
            _ => None,
        })
    }
}

/// A run over `frames` in an environment of its own, which knows what the journal says and the file it finds.
async fn run(
    frames: &[ServerFrame],
    message: &str,
    filed: Option<&str>,
    refusal: Refusal,
    (tools, calls): (ToolRegistry, Vec<Vec<StreamChunk>>),
) -> Fallible<Ran> {
    let mut h = Harness::new(vec![], tools)?;
    let provider = Arc::new(Counting {
        route: h.provider.route().clone(),
        refusal,
        calls: Mutex::new(calls),
        seen: Mutex::default(),
    });
    h.deps.provider = provider.clone();
    h.deps.route.context_window = Some(WINDOW);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.deps.limits.tool_result_bytes = 64 * 1024;
    h.sink_with(MemorySink::new(frames));
    let path = h.directory.path().join(HISTORY);
    if let (Some(text), Some(parent)) = (filed, path.parent()) {
        std::fs::create_dir_all(parent)?;
        std::fs::write(&path, text)?;
    }
    let sink = h.sink.clone();
    let Harness {
        directory, deps, ..
    } = h;
    let turn = UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: message.into(),
        attachments: vec![],
    };
    let outcome = Runner::new(deps)?
        .run(
            frames,
            Some(turn),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    Ok(Ran {
        outcome,
        frames: sink.frames(),
        asked: provider.asked(),
        filed: std::fs::read_to_string(directory.path().join(HISTORY)).unwrap_or_default(),
    })
}

fn no_tools() -> (ToolRegistry, Vec<Vec<StreamChunk>>) {
    (ToolRegistry::new(), vec![])
}

/// So many numbers of six digits each, one a line: 6 tokens of 7 bytes to the server, 2 to the estimate. A message may
/// have 64 KiB, so 9,300 of them.
fn numbers(count: usize) -> String {
    use std::fmt::Write as _;
    let mut text = String::from("Here is my list; what is its sum?\n");
    for number in 0..count {
        let _ = writeln!(text, "{}", 100_000 + number * 7919 % 900_000);
    }
    text
}

/// What the person is told of a message that alone is too long: about how long it is, and what the model takes.
fn said_too_long(ran: &Ran) -> TestResult {
    let failure = ran.failure().ok_or("the run didn't fail")?;
    let size = &failure["too_long"];
    assert_eq!(
        size["window"], WINDOW,
        "it names what the model takes: {failure}"
    );
    let count = size["tokens"].as_u64().ok_or("it names no size")?;
    assert!(
        (52_000..=60_000).contains(&count),
        "about what the server counted: {count}"
    );
    Ok(())
}

// TEST: CORE-E-049
/// The task isn't stuck: the message itself is said to be too long, and the next one is answered, in an environment that
/// knows only the journal. The list is whole in the history file, and the model is told where.
#[tokio::test]
async fn core_e_049_a_first_message_that_is_too_long_leaves_the_task_usable() -> TestResult {
    let list = numbers(8_900);
    let first = run(&[], &list, None, seen, no_tools()).await?;
    assert!(!first.answered(), "it can't be answered");
    assert_eq!(
        first.asked.len(),
        1,
        "there is nothing to leave out, so nothing to ask again"
    );
    said_too_long(&first)?;

    let next = run(
        &first.frames,
        "Say hello in one word.",
        Some(&first.filed)
            .filter(|text| !text.is_empty())
            .map(String::as_str),
        seen,
        no_tools(),
    )
    .await?;
    assert!(next.answered(), "the task is stuck");
    assert!(next.refused() <= 1, "{} refusals", next.refused());
    assert!(!next.given().contains(&list), "the list went along whole");
    assert!(next.given().contains(HISTORY), "where the rest is");
    assert_eq!(next.filed.matches(list.as_str()).count(), 1, "whole, once");

    // From then on nothing is refused any more.
    let third = run(
        &next.frames,
        "And in French?",
        Some(&next.filed),
        seen,
        no_tools(),
    )
    .await?;
    assert!(third.answered());
    assert_eq!(third.refused(), 0, "it is learned again in each run");
    Ok(())
}

// TEST: CORE-E-049
/// The same list as a later message: the first one, and what was said before, stay.
#[tokio::test]
async fn core_e_049_so_does_a_later_message_that_is_too_long() -> TestResult {
    let hello = run(&[], "My name is Kim.", None, seen, no_tools()).await?;
    assert!(hello.answered());
    let list = numbers(8_900);
    let long = run(&hello.frames, &list, None, seen, no_tools()).await?;
    assert!(!long.answered());
    assert!(
        long.asked.len() <= 3,
        "a summary and one more try at most: {}",
        long.asked.len()
    );
    assert!(
        (1..=2).contains(&long.refused()),
        "never asked a third time: {}",
        long.refused()
    );
    said_too_long(&long)?;
    let next = run(
        &long.frames,
        "Say hello in one word.",
        Some(&long.filed)
            .filter(|text| !text.is_empty())
            .map(String::as_str),
        seen,
        no_tools(),
    )
    .await?;
    assert!(next.answered(), "the task is stuck");
    assert!(next.refused() <= 1, "{} refusals", next.refused());
    assert!(next.given().contains("My name is Kim."));
    assert!(!next.given().contains(&list));
    assert_eq!(next.filed.matches(list.as_str()).count(), 1, "whole, once");
    Ok(())
}

/// A conversation of ordinary words, about `tokens` long to either count, in answered turns.
async fn talked(tokens: usize) -> Fallible<Vec<ServerFrame>> {
    let mut frames = vec![];
    for part in 0..8 {
        let text = format!(
            "Part {part}. {}",
            "ordinary words follow ".repeat(tokens / 8 * 7 / 2 / 22)
        );
        let ran = run(&frames, &text, None, seen, no_tools()).await?;
        assert!(ran.answered(), "the talk before must fit");
        frames = ran.frames;
    }
    Ok(frames)
}

fn read(id: &str) -> StreamChunk {
    StreamChunk::ToolCallDelta {
        index: 0,
        id: Some(id.into()),
        name: Some("read_file".into()),
        arguments_delta: "{\"path\":\"data.csv\"}".into(),
    }
}

// TEST: CORE-E-049
/// A result full of numbers in the middle of a run: the estimate sees room, the server doesn't. What came before is
/// summarised, the step is asked again, and the run goes on by itself.
#[tokio::test]
async fn core_e_049_a_dense_result_is_made_room_for_and_the_run_goes_on() -> TestResult {
    let frames = talked(16_000).await?;
    let dense = numbers(3_300);
    let tool = fake("read_file", true, vec![output(&dense, 0)])?;
    let ran = run(
        &frames,
        "Read data.csv and tell me how many lines it has.",
        None,
        seen,
        (registry(&[tool])?, vec![vec![read("c-1")]]),
    )
    .await?;
    assert!(ran.answered(), "it ended: {:?}", ran.failure());
    assert_eq!(ran.refused(), 1, "asked once more, no oftener");
    assert!(ran.given().contains(&dense), "the result itself stays");
    let summaries = ran
        .frames
        .iter()
        .skip(frames.len())
        .filter(|frame| {
            matches!(
                frame,
                ServerFrame::Event {
                    event: Event::Compaction { .. },
                    ..
                }
            )
        })
        .count();
    assert_eq!(summaries, 1);
    Ok(())
}

// TEST: CORE-E-049
/// A result that fits no request at all: it is summarised like the rest, the model is told where the whole of it stands, and
/// the run goes on by itself after one refusal.
#[tokio::test]
async fn core_e_049_a_result_that_never_fits_is_left_to_the_file() -> TestResult {
    let frames = talked(16_000).await?;
    let dense = numbers(5_600);
    let tool = fake("read_file", true, vec![output(&dense, 0)])?;
    let ran = run(
        &frames,
        "Read data.csv and tell me how many lines it has.",
        None,
        seen,
        (registry(&[tool])?, vec![vec![read("c-1")]]),
    )
    .await?;
    assert!(ran.answered(), "it ended: {:?}", ran.failure());
    assert_eq!(ran.refused(), 1);
    assert!(!ran.given().contains(&dense));
    assert!(ran.given().contains(HISTORY), "where it stands");
    assert!(
        ran.given().contains("Read data.csv"),
        "the message itself stays"
    );
    let next = run(
        &ran.frames,
        "Say hello in one word.",
        Some(&ran.filed),
        seen,
        no_tools(),
    )
    .await?;
    assert!(next.answered(), "the task is stuck");
    assert_eq!(next.refused(), 0);
    Ok(())
}

// TEST: CORE-E-049
/// What a refusal taught lasts until the next answer, which knows better: once the list is folded, plain results are counted
/// as plain again, or each few steps would cost a summary.
#[tokio::test]
async fn core_e_049_after_the_next_answer_the_route_counts_as_before() -> TestResult {
    let first = run(&[], &numbers(8_900), None, seen, no_tools()).await?;
    let plain = "ordinary words follow ".repeat(320);
    let results = (0..6).map(|part| output(&format!("part {part}: {plain}"), 0));
    let tool = fake("read_file", true, results.collect())?;
    let calls = (0..6).map(|part| {
        vec![StreamChunk::ToolCallDelta {
            index: 0,
            id: Some(format!("c-{part}")),
            name: Some("read_file".into()),
            arguments_delta: format!("{{\"path\":\"part-{part}.md\"}}"),
        }]
    });
    let ran = run(
        &first.frames,
        "Read the six parts, one after another.",
        None,
        seen,
        (registry(&[tool])?, calls.collect()),
    )
    .await?;
    assert!(ran.answered(), "it ended: {:?}", ran.failure());
    let summaries = ran.asked.iter().filter(|(request, _)| summarises(request));
    assert_eq!((ran.refused(), summaries.count()), (1, 1));
    Ok(())
}

/// Answered turns whose messages are lists, from a journal that says nothing of the route's count.
fn lists(runs: usize, each: usize) -> Fallible<Vec<ServerFrame>> {
    let mut events = Vec::new();
    for run in 1..=runs {
        let run_id: tqa_types::RunId = format!("r-{run}").parse()?;
        events.extend([
            Event::MessageUser {
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: None,
                text: format!("List {run}. {}", numbers(each)),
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
                text: "Noted.".into(),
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

// TEST: CORE-E-049
/// A server that names no count, and more lists than a first folding makes room for: the step is refused twice and never
/// asked a third time, though more could be folded. The next message does that and is answered.
#[tokio::test]
async fn core_e_049_a_step_is_never_asked_a_third_time() -> TestResult {
    let silent: Refusal = |_, _| http(413, "{\"message\":\"Input is too long.\"}".into());
    // The two lists that the first folding keeps are 32,400 tokens to the server, and by what the refusal taught about half.
    let frames = lists(4, 2_700)?;
    let ran = run(
        &frames,
        "What is in the last list?",
        None,
        silent,
        no_tools(),
    )
    .await?;
    assert_eq!(ran.refused(), 2);
    assert!(!ran.answered());
    let next = run(
        &ran.frames,
        "Say hello in one word.",
        Some(&ran.filed),
        silent,
        no_tools(),
    )
    .await?;
    assert!(next.answered(), "the task is stuck: {:?}", next.failure());
    Ok(())
}

// TEST: CORE-E-049
/// The summary's own request is as dense as what it sums up: it is made to fit by the same count, or the server would refuse
/// it too and the model could never write one.
#[tokio::test]
async fn core_e_049_the_summary_s_own_request_fits_as_well() -> TestResult {
    let frames = lists(24, 380)?;
    let ran = run(&frames, "What is in the last list?", None, seen, no_tools()).await?;
    assert!(ran.answered(), "it ended: {:?}", ran.failure());
    assert_eq!(ran.refused(), 1, "the step's first request alone");
    let written = ran.frames.iter().any(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::Compaction {
                    source: tqa_types::CompactionSource::Model,
                    ..
                },
                ..
            }
        )
    });
    assert!(written, "the model wrote it");
    Ok(())
}

// TEST: CORE-E-049
/// Controls: a refusal for another reason folds nothing and is said as before, and a long message in words that fits costs
/// not one request more.
#[tokio::test]
async fn core_e_049_nothing_changes_for_what_fits_or_fails_otherwise() -> TestResult {
    let words = "ordinary words follow ".repeat(2_700);
    let fits = run(&[], &words, None, seen, no_tools()).await?;
    assert!(fits.answered());
    assert_eq!(fits.asked.len(), 1);
    assert!(fits.given().contains(&words));

    let other: Refusal = |_, _| {
        http(
            400,
            "{\"error\":{\"message\":\"invalid tool schema: window size is not a string\"}}".into(),
        )
    };
    // Short enough before it that the estimate sees no need for a summary.
    let frames = talked(10_000).await?;
    let failed = run(&frames, &numbers(5_600), None, other, no_tools()).await?;
    assert!(!failed.answered());
    assert_eq!(failed.asked.len(), 1, "asked again without a reason");
    let failure = failed.failure().ok_or("no failure")?;
    assert!(failure.get("too_long").is_none(), "{failure}");
    Ok(())
}

/// How servers say it, each by a name of its own.
fn wordings() -> [(&'static str, Refusal); 9] {
    [
        ("counted, at most", seen),
        ("context_length_exceeded", |count, window| {
            http(
                400,
                format!(
                    "{{\"error\":{{\"message\":\"This model's maximum context length is {window} tokens. However, your messages resulted in {count} tokens.\",\"code\":\"context_length_exceeded\"}}}}"
                ),
            )
        }),
        ("prompt is too long", |count, window| {
            http(
                400,
                format!(
                    "{{\"type\":\"error\",\"error\":{{\"type\":\"invalid_request_error\",\"message\":\"prompt is too long: {count} tokens > {window} maximum\"}}}}"
                ),
            )
        }),
        ("available context size", |count, window| {
            http(
                400,
                format!(
                    "{{\"error\":{{\"code\":400,\"message\":\"request ({count} tokens) exceeds the available context size ({window} tokens), try increasing it\"}}}}"
                ),
            )
        }),
        ("input length", |count, window| {
            http(
                400,
                format!(
                    "{{\"message\":\"The input ({count} tokens) is longer than the model's context length ({window} tokens).\"}}"
                ),
            )
        }),
        ("maximum prompt", |_, window| {
            http(
                400,
                format!("{{\"error\":\"the maximum prompt length is {window}\"}}"),
            )
        }),
        ("input is too long, no count", |_, _| {
            http(
                413,
                "{\"message\":\"Input is too long for requested model.\"}".into(),
            )
        }),
        ("max_prompt_tokens", |count, _| {
            http(
                422,
                format!(
                    "{{\"error\":{{\"param\":\"max_prompt_tokens\",\"message\":\"{count} given\"}}}}"
                ),
            )
        }),
        ("inside the stream", |_, _| LlmError::Model {
            code: "context_length_exceeded".into(),
            message: Some("Your input exceeds the context window of this model.".into()),
        }),
    ]
}

// TEST: CORE-U-109
/// Each server says it in its own words, with or without its count; none of them leaves the task stuck.
#[tokio::test]
async fn core_u_109_every_server_s_words_for_it_are_known() -> TestResult {
    for (name, refusal) in wordings() {
        let first = run(&[], &numbers(8_900), None, refusal, no_tools()).await?;
        assert!(!first.answered(), "{name}");
        let failure = first.failure().ok_or("no failure")?;
        assert_eq!(failure["too_long"]["window"], WINDOW, "{name}: {failure}");
        // Its limit is no count: where it names no other number, none is said.
        let counts = ![
            "maximum prompt",
            "input is too long, no count",
            "inside the stream",
        ]
        .contains(&name);
        assert_eq!(
            failure["too_long"]["tokens"].is_u64(),
            counts,
            "{name}: {failure}"
        );
        let next = run(
            &first.frames,
            "Say hello in one word.",
            Some(&first.filed)
                .filter(|text| !text.is_empty())
                .map(String::as_str),
            refusal,
            no_tools(),
        )
        .await?;
        assert!(next.answered(), "{name}: the task is stuck");
        assert!(next.refused() <= 1, "{name}: {}", next.refused());
    }
    Ok(())
}

// TEST: CORE-U-109
/// A count that can't be true changes nothing beyond the estimator's own bound of 3.5: the task still works, without a
/// summary for each message.
#[tokio::test]
async fn core_u_109_an_absurd_count_is_bounded() -> TestResult {
    let absurd: Refusal = |_, window| {
        http(
            400,
            format!("999999999999 prompt tokens (at most {window})"),
        )
    };
    let first = run(&[], &numbers(8_900), None, absurd, no_tools()).await?;
    let mut frames = first.frames;
    let mut filed = first.filed;
    for (at, text) in ["Say hello.", "And in French?", "And in Danish?"]
        .into_iter()
        .enumerate()
    {
        let ran = run(
            &frames,
            text,
            Some(&filed)
                .filter(|text| !text.is_empty())
                .map(String::as_str),
            absurd,
            no_tools(),
        )
        .await?;
        assert!(ran.answered(), "{text}");
        assert!(
            at == 0 || ran.asked.len() == 1,
            "{text}: {} requests",
            ran.asked.len()
        );
        (frames, filed) = (ran.frames, ran.filed);
    }
    Ok(())
}
