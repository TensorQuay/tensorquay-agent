//! CORE-U-102: a file the model's server can't take never ends a task. Measured on 25 Dec 2026 against a hosted model:
//! half a PNG, or an OGG cut after its first bytes, and the server answers 502. What the agent read goes out with every
//! later request while it is among the latest, so one damaged file failed that run and every message after it.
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

const LEFT_OUT: &str =
    "left out, because this model's server failed with it in the request: the file may be damaged.";
const GOOD: u8 = 1;
/// The last byte of a file this server fails with.
const DAMAGED: u8 = 0xEE;

/// A model server that fails with `status` whatever holds a damaged file, and otherwise answers by its script.
struct Server {
    script: FakeProvider,
    status: u16,
    /// Each request's files by their last byte.
    asked: Mutex<Vec<Vec<u8>>>,
}

impl Server {
    fn new(h: &Harness, status: u16, script: Vec<ProviderReply>) -> Arc<Self> {
        let route = h.provider.route().clone();
        let script = FakeProvider::new(route, script, Arc::new(h.sleeper.clone()));
        Arc::new(Self {
            script,
            status,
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
            return Err(LlmError::Http {
                status: self.status,
                body_excerpt: "upstream stream ended without a final response".into(),
            });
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
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: attachments.iter().map(|path| (*path).into()).collect(),
    }
}

fn read(path: &str) -> ProviderReply {
    calls(&[("r1", "read_file", &format!(r#"{{"path":"{path}"}}"#))])
}

/// One message of a task on `history`, on a server that fails with `status` over a damaged file: how its run ended,
/// the history after it, and the server. Everything else is made anew, as for the next run of a real task.
async fn message(
    (status, script): (u16, Vec<ProviderReply>),
    history: &[ServerFrame],
    turn: UserTurn,
) -> Result<(RunOutcome, Vec<ServerFrame>, Arc<Server>), Box<dyn Error>> {
    let mut h = harness()?;
    let server = Server::new(&h, status, script);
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
    // What it learned holds for the rest of the run: a later step doesn't pay for it again.
    let script = vec![read("uploads/good.png"), answer()];
    let turn = says("what is this?", &["uploads/damaged.png"]);
    let (outcome, _, server) = message((400, script), &[], turn).await?;
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(server.asked(), [vec![DAMAGED], vec![], vec![]]);
    Ok(())
}

// TEST: CORE-U-102
#[tokio::test]
async fn core_u_102_a_failure_that_isnt_the_files_stays_the_servers_own() -> TestResult {
    let limited = || ProviderReply {
        delay: std::time::Duration::ZERO,
        result: Err(LlmError::RateLimited { retry_after: None }),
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
            vec![limited(), limited(), limited()],
            vec![good(), good(), good()],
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
