//! CORE-U-102: a file the model's server can't take never ends a task. Measured on 25 Dec 2026 against a hosted model:
//! half a PNG, or an OGG cut after its first bytes, and the server answers 502. What the agent read goes out with every
//! later request while it is among the latest, so one damaged file failed that run and every message after it.
#[allow(
    dead_code,
    reason = "This suite doesn't inspect the recorded requests."
)]
#[path = "../../tqa-llm/tests/fixtures/sse_server.rs"]
mod sse_server;
mod support;
use async_trait::async_trait;
use std::{
    error::Error,
    fs,
    sync::{Arc, Mutex, PoisonError},
};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, UserTurn};
use tqa_llm::{CompletionRequest, CompletionStream, ContentPart, LlmError, ModelProvider, Route};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_tools::{ToolRegistry, builtin::ReadFile};
use tqa_types::{ErrorCode, Event, ServerFrame};

const LEFT_OUT: &str = "left out, because this model's server failed with it in the request: the file may be damaged, or the \
     server had a short failure.";
const GOOD: u8 = 1;
/// The last byte of a file this server fails with.
const DAMAGED: u8 = 0xEE;

/// How a server fails over a damaged file: with an HTTP status, or with an error inside the stream it began.
enum Failure {
    Status(u16),
    /// The errors of its next answers, as this app's own reader makes them.
    InStream(Mutex<Vec<LlmError>>),
}

impl From<u16> for Failure {
    fn from(status: u16) -> Self {
        Self::Status(status)
    }
}

/// A model server that fails with `failure` whatever holds a damaged file, and otherwise answers by its script.
struct Server {
    script: FakeProvider,
    failure: Failure,
    /// Each request's files by their last byte.
    asked: Mutex<Vec<Vec<u8>>>,
}

impl Server {
    fn new(h: &Harness, failure: impl Into<Failure>, script: Vec<ProviderReply>) -> Arc<Self> {
        let route = h.provider.route().clone();
        let script = FakeProvider::new(route, script, Arc::new(h.sleeper.clone()));
        Arc::new(Self {
            script,
            failure: failure.into(),
            asked: Mutex::default(),
        })
    }
    fn asked(&self) -> Vec<Vec<u8>> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn files(request: &CompletionRequest) -> Vec<u8> {
    request
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|part| match part {
            ContentPart::Image { data, .. } | ContentPart::Audio { data, .. } => {
                data.last().copied()
            }
            _ => None,
        })
        .collect()
}

#[async_trait]
impl ModelProvider for Server {
    fn route(&self) -> &Route {
        self.script.route()
    }
    async fn complete(
        &self,
        request: CompletionRequest,
        cancel: CancellationToken,
    ) -> Result<CompletionStream, LlmError> {
        let files = files(&request);
        let damaged = files.contains(&DAMAGED);
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(files);
        if damaged {
            return match &self.failure {
                Failure::Status(status) => Err(LlmError::Http {
                    status: *status,
                    body_excerpt: "upstream stream ended without a final response".into(),
                }),
                Failure::InStream(errors) => {
                    let error = errors.lock().unwrap_or_else(PoisonError::into_inner).pop();
                    let error = error.ok_or(LlmError::Cancelled)?;
                    Ok(Box::pin(futures::stream::iter([Err(error)])))
                }
            };
        }
        self.script.complete(request, cancel).await
    }
}

fn picture(last: u8) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n".as_slice(), &[0, 0, 0, 13, last]].concat()
}

fn harness() -> Result<Harness, Box<dyn Error>> {
    let mut tools = ToolRegistry::new();
    tools.register(Arc::new(ReadFile::new()))?;
    let mut h = Harness::new(vec![], tools)?;
    h.deps.route.vision = true;
    h.deps.route.hearing = true;
    let uploads = h.directory.path().join("uploads");
    fs::create_dir_all(&uploads)?;
    fs::write(uploads.join("damaged.png"), picture(DAMAGED))?;
    fs::write(uploads.join("good.png"), picture(GOOD))?;
    let wav = [b"RIFF\0\0\0\0WAVE".as_slice(), &[DAMAGED]].concat();
    fs::write(uploads.join("damaged.wav"), wav)?;
    Ok(h)
}

fn says(text: &str, attachments: &[&str]) -> UserTurn {
    UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: attachments.iter().map(|path| (*path).into()).collect(),
    }
}

fn read(path: &str) -> ProviderReply {
    read_as("r1", path)
}

fn read_as(call: &str, path: &str) -> ProviderReply {
    calls(&[(call, "read_file", &format!(r#"{{"path":"{path}"}}"#))])
}

/// One message of a task on `history`, on a server that fails with `status` over a damaged file: how its run ended,
/// the history after it, and the server. Everything else is made anew, as for the next run of a real task.
async fn message(
    (failure, script): (impl Into<Failure>, Vec<ProviderReply>),
    history: &[ServerFrame],
    turn: UserTurn,
) -> Result<(RunOutcome, Vec<ServerFrame>, Arc<Server>), Box<dyn Error>> {
    let mut h = harness()?;
    let server = Server::new(&h, failure, script);
    h.deps.provider = server.clone();
    h.sink_with(MemorySink::new(history));
    let runner = Runner::new(h.deps)?;
    let outcome = drive(
        runner.run(
            history,
            Some(turn),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    Ok((outcome, h.sink.frames(), server))
}

fn retries(frames: &[ServerFrame]) -> Vec<(u64, String)> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event:
                    Event::ProviderRetry {
                        delay_ms, reason, ..
                    },
                ..
            } => Some((*delay_ms, reason.clone())),
            _ => None,
        })
        .collect()
}

/// The text the model read last for the results and the person's messages.
fn told(server: &Server) -> String {
    server
        .script
        .requests()
        .last()
        .into_iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.content)
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_damaged_picture_the_agent_read_ends_neither_its_run_nor_the_next()
-> TestResult {
    let script = vec![read("uploads/damaged.png"), answer()];
    let (outcome, history, server) =
        message((502, script), &[], says("look at the picture", &[])).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    // The step's usual tries, the last of them without the picture.
    assert_eq!(
        server.asked(),
        [vec![], vec![DAMAGED], vec![DAMAGED], vec![]]
    );
    assert!(
        told(&server).contains(&format!("[This picture is {LEFT_OUT}")),
        "{}",
        told(&server)
    );
    // The next message has nothing to do with the picture. It is asked again without the earlier run's file alone, so a
    // picture that comes with the message itself is still seen.
    let turn = says("hello, and what is this?", &["uploads/good.png"]);
    let (outcome, after, server) = message((502, vec![answer()]), &history, turn).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(server.asked(), [vec![DAMAGED, GOOD], vec![GOOD]]);
    assert_eq!(retries(&after[history.len()..]).len(), 1);
    Ok(())
}

/// A server can fail over a file with 503 too, which otherwise says that it is busy: with files in the request it gets the
/// usual tries, the last without them, before anybody waits for it.
// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_503_to_a_request_with_files_is_asked_without_them_before_any_long_wait()
-> TestResult {
    let script = vec![read("uploads/damaged.png"), answer()];
    let (outcome, history, server) =
        message((503, script), &[], says("look at the picture", &[])).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(
        server.asked(),
        [vec![], vec![DAMAGED], vec![DAMAGED], vec![]]
    );
    let waits = retries(&history);
    assert!(waits.iter().all(|(ms, _)| *ms <= 4000), "{waits:?}");
    // It was busy after all: without the files it is waited for like any other (CORE-E-091).
    let turn = says("what is this?", &["uploads/good.png"]);
    let script = vec![http(503), http(503), http(503), answer()];
    let (outcome, history, server) = message((503, script), &[], turn).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(server.asked(), [vec![GOOD], vec![GOOD], vec![], vec![]]);
    let last = retries(&history).last().map(|(ms, _)| *ms);
    assert_eq!(last, Some(5000));
    Ok(())
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_server_that_refuses_a_file_is_asked_again_at_once_without_it() -> TestResult {
    for (path, kind) in [
        ("uploads/damaged.png", "picture"),
        ("uploads/damaged.wav", "sound"),
    ] {
        let script = vec![read(path), answer()];
        let (outcome, history, server) = message((400, script), &[], says("look", &[])).await?;
        assert_eq!(outcome, RunOutcome::Completed, "{kind}");
        assert_eq!(server.asked(), [vec![], vec![DAMAGED], vec![]], "{kind}");
        assert_eq!(retries(&history), [(0, "http 400".to_owned())], "{kind}");
        assert!(
            told(&server).contains(LEFT_OUT),
            "{kind}: {}",
            told(&server)
        );
        // The next message: first without the earlier run's file, which is enough.
        let (outcome, _, server) =
            message((400, vec![answer()]), &history, says("hello", &[])).await?;
        assert_eq!(outcome, RunOutcome::Completed, "{kind}");
        assert_eq!(server.asked(), [vec![DAMAGED], vec![]], "{kind}");
    }
    Ok(())
}

/// Word for word what a hosted model answered on 25 Dec 2026 to half a picture: status 200, then this event.
const REFUSED_PICTURE: &str = concat!(
    "event: error\n",
    r#"data: {"type":"error","error":{"message":"input_image image_url could not parse image: unexpected end of file","type":"invalid_request_error","param":null,"code":null}}"#,
    "\n\n"
);

/// What this app's own reader makes of the event, for each of a step's tries.
async fn refused_in_the_stream(event: &str) -> Result<Failure, Box<dyn Error>> {
    let server = sse_server::SseServer::start(vec![vec![event.to_owned()]; 5]).await?;
    let routes = tqa_llm::Registry::from_toml(&format!(
        "[[routes]]\nname='test'\nprotocol='openai_responses'\nbase_url='{}'\nmodel='m'\nauth={{kind='none'}}\n",
        server.base_url
    ))?;
    let clock = tqa_testkit::FakeClock::new();
    let provider = tqa_llm::provider_for(
        routes.get("test").ok_or("missing route")?.clone(),
        None,
        tqa_llm::HttpConfig::new(tqa_llm::StreamLimits::RECOMMENDED),
        Arc::new(clock.clone()),
        Arc::new(tqa_testkit::FakeSleeper::new(clock)),
    )?;
    let request = CompletionRequest {
        messages: vec![tqa_llm::Message {
            role: tqa_llm::Role::User,
            content: vec![ContentPart::Text("look".into())],
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
        }],
        ..CompletionRequest::default()
    };
    let mut errors = Vec::new();
    for _ in 0..5 {
        let mut stream = provider
            .complete(request.clone(), CancellationToken::new())
            .await?;
        match futures::StreamExt::next(&mut stream).await {
            Some(Err(error)) => errors.push(error),
            other => return Err(format!("not a failure: {other:?}").into()),
        }
    }
    Ok(Failure::InStream(Mutex::new(errors)))
}

// TEST: CORE-U-102
/// A server that fails inside its stream over the file fails as one that answers 502; one that says it is overloaded
/// says nothing about the file, which then stays.
#[tokio::test]
async fn core_u_102_a_failure_inside_the_stream_counts_as_the_servers() -> TestResult {
    let event =
        |error: &str| format!("event: error\ndata: {{\"type\":\"error\",\"error\":{error}}}\n\n");
    for error in [
        r#"{"message":"internal","type":"server_error","code":null}"#,
        r#"{"message":"bad gateway","code":502}"#,
    ] {
        let script = vec![read("uploads/damaged.png"), answer()];
        let failure = refused_in_the_stream(&event(error)).await?;
        let (outcome, _, server) = message((failure, script), &[], says("look", &[])).await?;
        assert_eq!(outcome, RunOutcome::Completed, "{error}");
        assert_eq!(
            server.asked(),
            [vec![], vec![DAMAGED], vec![DAMAGED], vec![]],
            "{error}"
        );
    }
    let failure =
        refused_in_the_stream(&event(r#"{"message":"busy","code":"overloaded"}"#)).await?;
    let script = vec![read("uploads/damaged.png"), answer()];
    let (outcome, _, server) = message((failure, script), &[], says("look", &[])).await?;
    assert!(matches!(outcome, RunOutcome::Failed { .. }), "{outcome:?}");
    // Asked as often as a busy server is (CORE-E-092), each time with the file.
    let with = || vec![DAMAGED];
    assert_eq!(
        server.asked(),
        [vec![], with(), with(), with(), with(), with()]
    );
    Ok(())
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_refusal_inside_the_stream_is_asked_again_without_the_file() -> TestResult {
    let script = vec![read("uploads/damaged.png"), answer()];
    let refusal = refused_in_the_stream(REFUSED_PICTURE).await?;
    let (outcome, history, server) = message((refusal, script), &[], says("look", &[])).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(server.asked(), [vec![], vec![DAMAGED], vec![]]);
    assert!(told(&server).contains(LEFT_OUT), "{}", told(&server));
    // The task's history says why it was asked again.
    let journal = serde_json::to_string(&history)?;
    assert!(
        journal.contains("could not parse image: unexpected end of file"),
        "{journal}"
    );
    // The next message is answered.
    let refusal = refused_in_the_stream(REFUSED_PICTURE).await?;
    let (outcome, _, server) =
        message((refusal, vec![answer()]), &history, says("hello", &[])).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(server.asked(), [vec![DAMAGED], vec![]]);
    Ok(())
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_damaged_file_of_the_persons_own_is_left_out_with_its_name() -> TestResult {
    let turn = says(
        "what is this?",
        &["uploads/damaged.png", "uploads/good.png"],
    );
    let (outcome, _, server) = message((502, vec![answer()]), &[], turn).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let both = vec![DAMAGED, GOOD];
    assert_eq!(server.asked(), [both.clone(), both, vec![]]);
    let told = told(&server);
    for name in ["damaged.png", "good.png"] {
        assert!(
            told.contains(&format!("\"/workspace/uploads/{name}\": {LEFT_OUT}")),
            "{told}"
        );
    }
    // The two that failed stay out for the rest of the run; read again by itself, the good one arrives.
    let script = vec![read("uploads/good.png"), answer()];
    let turn = says(
        "what is this?",
        &["uploads/damaged.png", "uploads/good.png"],
    );
    let (outcome, _, server) = message((400, script), &[], turn).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(server.asked(), [vec![DAMAGED, GOOD], vec![], vec![GOOD]]);
    Ok(())
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_converted_copy_goes_out_in_the_same_run() -> TestResult {
    // The agent reads the damaged picture, then the copy it made; with new identifiers and, as some servers do, with the
    // same one for every step.
    for (first, second) in [("r1", "r2"), ("call_0", "call_0")] {
        let script = vec![
            read_as(first, "uploads/damaged.png"),
            read_as(second, "uploads/good.png"),
            answer(),
        ];
        let (outcome, history, server) = message((400, script), &[], says("look", &[])).await?;
        assert_eq!(outcome, RunOutcome::Completed, "{first}");
        assert_eq!(
            server.asked(),
            [vec![], vec![DAMAGED], vec![], vec![GOOD]],
            "{first}"
        );
        // The damaged one still has its sentence and only it.
        assert_eq!(told(&server).matches(LEFT_OUT).count(), 1, "{first}");
        // The next message pays for the damaged one once more; then both of the earlier run are out.
        let (outcome, _, server) =
            message((400, vec![answer()]), &history, says("hello", &[])).await?;
        assert_eq!(outcome, RunOutcome::Completed, "{first}");
        assert_eq!(server.asked(), [vec![DAMAGED, GOOD], vec![]], "{first}");
    }
    Ok(())
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_conversation_too_long_keeps_its_own_words() -> TestResult {
    for body in [
        r#"{"error":{"code":"context_length_exceeded","message":"maximum context length is 8192 tokens"}}"#,
        // A local server's words.
        r#"{"error":{"code":400,"message":"the request exceeds the available context size, try increasing it","type":"exceed_context_size_error"}}"#,
    ] {
        let long = ProviderReply {
            delay: std::time::Duration::ZERO,
            result: Err(LlmError::Http {
                status: 400,
                body_excerpt: body.into(),
            }),
        };
        let turn = says("what is this?", &["uploads/good.png"]);
        let (outcome, history, server) = message((400, vec![long]), &[], turn).await?;
        assert!(matches!(outcome, RunOutcome::Failed { .. }), "{outcome:?}");
        assert_eq!(server.asked(), [vec![GOOD]]);
        assert!(retries(&history).is_empty());
    }
    Ok(())
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_failure_that_isnt_the_files_stays_the_servers_own() -> TestResult {
    let limited = || ProviderReply {
        delay: std::time::Duration::ZERO,
        result: Err(LlmError::RateLimited {
            retry_after: None,
            message: None,
            code: None,
        }),
    };
    let good = || vec![GOOD];
    for (failures, expected, reason) in [
        // It fails without the picture too: the usual three tries, or one more after a refusal.
        (
            vec![http(502), http(502), http(502)],
            vec![good(), good(), vec![]],
            "502",
        ),
        (vec![http(400), http(400)], vec![good(), vec![]], "400"),
        // A key it doesn't take, and a limit: nothing about the picture.
        (vec![http(401)], vec![good()], "401"),
        (
            (0..5).map(|_| limited()).collect(),
            (0..5).map(|_| good()).collect(),
            "rate_limited",
        ),
    ] {
        let turn = says("what is this?", &["uploads/good.png"]);
        let (outcome, _, server) = message((502, failures), &[], turn).await?;
        assert!(
            matches!(&outcome, RunOutcome::Failed { code: ErrorCode::ProviderError, reason: said } if said.contains(reason)),
            "{reason}: {outcome:?}"
        );
        assert_eq!(server.asked(), expected, "{reason}");
    }
    Ok(())
}

/// Six completed runs of about 600 tokens each: enough for a compaction in a window of 8,192.
fn long_history() -> Result<Vec<ServerFrame>, Box<dyn Error>> {
    let mut events = Vec::new();
    for index in 1..=6_u64 {
        let run_id: tqa_types::RunId = format!("r-{}", u64::try_from(events.len())? + 1).parse()?;
        events.extend([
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
            Event::TextDelta {
                text: format!("answer {index}. {}", "x".repeat(2_000)),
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

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_compaction_in_between_brings_no_damaged_file_back() -> TestResult {
    let history = long_history()?;
    let mut h = harness()?;
    h.deps.route.context_window = Some(8192);
    h.deps.route.max_output = Some(1024);
    // Read after the damaged picture, it makes the run fold the older turns, so every message moves.
    let long = "a line of plain words\n".repeat(600);
    fs::write(h.directory.path().join("long.txt"), long)?;
    let script = vec![
        read_as("r1", "uploads/damaged.png"),
        read_as("r2", "long.txt"),
        answer(),
        answer(),
        answer(),
    ];
    let server = Server::new(&h, 400, script);
    h.deps.provider = server.clone();
    h.sink_with(MemorySink::new(&history));
    let outcome = drive(
        Runner::new(h.deps)?.run(
            &history,
            Some(says("look", &[])),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    assert_eq!(outcome, RunOutcome::Completed);
    let folded = h
        .sink
        .events()
        .iter()
        .any(|event| matches!(event, Event::Compaction { .. }));
    assert!(folded, "the case needs a compaction");
    let damaged = server
        .asked()
        .iter()
        .filter(|files| files.contains(&DAMAGED))
        .count();
    assert_eq!(damaged, 1, "{:?}", server.asked());
    Ok(())
}
