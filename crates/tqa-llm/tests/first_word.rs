//! LLM-U-068: a model server that is alive and writes nothing is cut at its own limit, and a model that writes, thinks
//! visibly or opens a tool call never is (found on 1 Jan 2027: a run held for eleven minutes by signs of life).

use futures::StreamExt as _;
use serde_json::{Value, json};
use std::{error::Error, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpListener,
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;
use tqa_llm::{
    CompletionRequest, CompletionStream, ContentPart, HttpConfig, LlmError, Message, Registry,
    Role, StreamChunk, StreamLimits, TimeoutKind, provider_for,
};
use tqa_testkit::{FakeClock, FakeSleeper};

type Tested = Result<(), Box<dyn Error>>;

/// The limit of these cases, and a silence limit above it, as the runtime's is.
const WORD: Duration = Duration::from_mins(11);
/// The same but for its last second.
const ALMOST: Duration = Duration::from_secs(659);
const IDLE: Duration = Duration::from_secs(915);
/// How long something may take that waits for no clock.
const PROMPT: Duration = Duration::from_secs(5);

/// A server that answers one request with its headers, then sends what the test hands it, when the test does.
struct Server {
    pieces: mpsc::UnboundedSender<String>,
    clock: FakeClock,
    sleeper: FakeSleeper,
    stream: CompletionStream,
    cancel: CancellationToken,
}

impl Server {
    async fn start(protocol: &str, word: Option<Duration>) -> Result<Self, Box<dyn Error>> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let base = format!("http://{}/v1", listener.local_addr()?);
        let (pieces, mut given) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await?;
            let mut seen = vec![0; 65536];
            let _ = socket.read(&mut seen).await?;
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")
                .await?;
            while let Some(piece) = given.recv().await {
                socket.write_all(piece.as_bytes()).await?;
                socket.flush().await?;
            }
            Ok::<(), std::io::Error>(())
        });
        let clock = FakeClock::new();
        let sleeper = FakeSleeper::new(clock.clone());
        let route = Registry::from_toml(&format!(
            "[[routes]]\nname='test'\nprotocol='{protocol}'\nbase_url='{base}'\nmodel='m'\nauth={{kind='none'}}\nmax_output=4096\n"
        ))?
        .get("test")
        .cloned()
        .ok_or("missing route")?;
        let provider = provider_for(
            route,
            None,
            HttpConfig {
                first_word_timeout: word,
                idle_timeout: IDLE,
                ..HttpConfig::new(StreamLimits::RECOMMENDED)
            },
            Arc::new(clock.clone()),
            Arc::new(sleeper.clone()),
        )?;
        let cancel = CancellationToken::new();
        let request = CompletionRequest {
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentPart::Text("Say something.".into())],
                tool_calls: vec![],
                tool_call_id: None,
                name: None,
            }],
            ..CompletionRequest::default()
        };
        let stream = provider.complete(request, cancel.clone()).await?;
        Ok(Self {
            pieces,
            clock,
            sleeper,
            stream,
            cancel,
        })
    }

    /// Waits until the limit for the first word runs (`true`) or no longer does.
    async fn limited(&self, runs: bool) -> Result<(), &'static str> {
        tokio::time::timeout(PROMPT, async {
            while self.sleeper.pending_durations().contains(&WORD) != runs {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .map_err(|_| {
            if runs {
                "nothing limits the wait for the first word"
            } else {
                "the limit still runs after the first word"
            }
        })
    }

    /// The next piece says that the model has begun, which no other piece of a call kept back shows (CORE-E-100).
    async fn says_begun(&mut self, case: &str) -> Tested {
        let piece = tokio::time::timeout(PROMPT, self.stream.next()).await?;
        assert!(
            matches!(piece, Some(Ok(StreamChunk::Begun))),
            "{case}: {piece:?}"
        );
        Ok(())
    }

    /// Reads on until the stream ends, or fails.
    async fn ended(&mut self) {
        while let Some(Ok(_)) = self.stream.next().await {}
    }

    /// The rest of the stream: how many pieces came, and the error that ended it.
    async fn rest(&mut self) -> Result<(usize, Option<LlmError>), Box<dyn Error>> {
        Ok(tokio::time::timeout(PROMPT, async {
            let mut count = 0;
            while let Some(chunk) = self.stream.next().await {
                match chunk {
                    Ok(_) => count += 1,
                    Err(error) => return (count, Some(error)),
                }
            }
            (count, None)
        })
        .await?)
    }
}

fn event(value: &Value) -> String {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .map_or_else(String::new, |kind| format!("event: {kind}\n"));
    format!("{kind}data: {value}\n\n")
}

fn chat(delta: &Value) -> String {
    event(&json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]}))
}

const CHAT: &str = "openai_chat";
const RESPONSES: &str = "openai_responses";
const MESSAGES: &str = "anthropic_messages";

fn added(item: &Value) -> String {
    event(&json!({"type": "response.output_item.added", "output_index": 0, "item": item}))
}

fn opened(block: &Value) -> String {
    event(&json!({"type": "content_block_start", "index": 0, "content_block": block}))
}

/// What says that a server lives, and holds no word of the model's.
fn signs_of_life() -> Vec<(&'static str, &'static str, String)> {
    let mut signs = Vec::new();
    for protocol in [CHAT, RESPONSES, MESSAGES] {
        signs.push((protocol, "a comment", ": keep-alive\n\n".to_owned()));
        signs.push((protocol, "a blank line", "\n".to_owned()));
    }
    signs.extend([
        (CHAT, "an empty delta", chat(&json!({}))),
        (CHAT, "a role alone", chat(&json!({"role": "assistant"}))),
        (
            CHAT,
            "an empty text",
            chat(&json!({"role": "assistant", "content": ""})),
        ),
        (
            CHAT,
            "an empty thought",
            chat(&json!({"reasoning_content": ""})),
        ),
        (
            RESPONSES,
            "in progress",
            event(&json!({"type": "response.in_progress", "response": {"object": "response", "output": [], "status": "in_progress"}})),
        ),
        (MESSAGES, "a ping", event(&json!({"type": "ping"}))),
    ]);
    signs
}

#[tokio::test]
async fn llm_u_068_signs_of_life_are_no_word() -> Tested {
    for (protocol, name, sign) in signs_of_life() {
        let case = format!("{protocol}: {name}");
        let mut server = Server::start(protocol, Some(WORD)).await?;
        server
            .limited(true)
            .await
            .map_err(|error| format!("{case}: {error}"))?;
        for _ in 0..10 {
            server.pieces.send(sign.clone())?;
            server.clock.advance(Duration::from_mins(1))?;
        }
        server.clock.advance(Duration::from_secs(59))?;
        tokio::time::sleep(Duration::from_millis(20)).await;
        server
            .limited(true)
            .await
            .map_err(|error| format!("{case}, a second before the limit: {error}"))?;
        server.clock.advance(Duration::from_secs(1))?;
        let (_, error) = server.rest().await?;
        assert!(
            matches!(error, Some(LlmError::Timeout(TimeoutKind::FirstWord))),
            "{case}: {error:?}"
        );
    }
    Ok(())
}

/// An announced item or block without anything in it: a reasoning model sends it at once, and may then hang.
#[tokio::test]
async fn llm_u_068_an_announcement_is_no_word() -> Tested {
    let begun = event(
        &json!({"type": "message_start", "message": {"id": "m", "role": "assistant", "type": "message", "content": [], "usage": {"input_tokens": 1, "output_tokens": 0}}}),
    );
    for (protocol, name, announced) in [
        (
            RESPONSES,
            "a thinking item",
            added(&json!({"type": "reasoning", "id": "rs_0"})),
        ),
        (
            RESPONSES,
            "a message item",
            added(&json!({"type": "message", "id": "msg_0", "role": "assistant", "content": []})),
        ),
        (
            MESSAGES,
            "a thinking block",
            format!(
                "{begun}{}",
                opened(&json!({"type": "thinking", "thinking": "", "signature": ""}))
            ),
        ),
        (
            MESSAGES,
            "a text block",
            format!("{begun}{}", opened(&json!({"type": "text", "text": ""}))),
        ),
    ] {
        let case = format!("{protocol}: {name}");
        let mut server = Server::start(protocol, Some(WORD)).await?;
        server
            .limited(true)
            .await
            .map_err(|error| format!("{case}: {error}"))?;
        server.pieces.send(announced)?;
        tokio::time::sleep(Duration::from_millis(20)).await;
        server.clock.advance(WORD)?;
        let (_, error) = server.rest().await?;
        assert!(
            matches!(error, Some(LlmError::Timeout(TimeoutKind::FirstWord))),
            "{case}: {error:?}"
        );
    }
    Ok(())
}

/// The model's first word of each kind. Responses and Messages keep a call's pieces back until it is whole, so the
/// open call itself has to count: a healthy model may write one for longer than the limit.
fn words() -> Vec<(&'static str, &'static str, String)> {
    let begun = event(
        &json!({"type": "message_start", "message": {"id": "m", "role": "assistant", "type": "message", "content": [], "usage": {"input_tokens": 1, "output_tokens": 0}}}),
    );
    let block = |opened_as: Value, delta: Value| {
        format!(
            "{begun}{}{}",
            opened(&opened_as),
            event(&json!({"type": "content_block_delta", "index": 0, "delta": delta}))
        )
    };
    vec![
        (CHAT, "text", chat(&json!({"content": "Here"}))),
        (CHAT, "a thought", chat(&json!({"reasoning_content": "Hm"}))),
        (
            CHAT,
            "a thought, the other name",
            chat(&json!({"reasoning": "Hm"})),
        ),
        (
            CHAT,
            "a tool call",
            chat(
                &json!({"tool_calls": [{"index": 0, "id": "c", "type": "function", "function": {"name": "shell", "arguments": ""}}]}),
            ),
        ),
        (
            RESPONSES,
            "text",
            event(
                &json!({"type": "response.output_text.delta", "output_index": 0, "content_index": 0, "delta": "Here"}),
            ),
        ),
        (
            RESPONSES,
            "a thought",
            event(
                &json!({"type": "response.reasoning_text.delta", "output_index": 0, "content_index": 0, "delta": "Hm"}),
            ),
        ),
        (
            RESPONSES,
            "a thought's summary",
            event(
                &json!({"type": "response.reasoning_summary_text.delta", "output_index": 0, "summary_index": 0, "delta": "Hm"}),
            ),
        ),
        (
            RESPONSES,
            "an open tool call",
            added(
                &json!({"type": "function_call", "id": "fc", "call_id": "c", "name": "shell", "arguments": ""}),
            ),
        ),
        (
            MESSAGES,
            "text",
            block(
                json!({"type": "text", "text": ""}),
                json!({"type": "text_delta", "text": "Here"}),
            ),
        ),
        (
            MESSAGES,
            "a thought",
            block(
                json!({"type": "thinking", "thinking": "", "signature": ""}),
                json!({"type": "thinking_delta", "thinking": "Hm"}),
            ),
        ),
        (
            MESSAGES,
            "an open tool call",
            format!(
                "{begun}{}",
                opened(&json!({"type": "tool_use", "id": "c", "name": "shell", "input": {}}))
            ),
        ),
    ]
}

#[tokio::test]
async fn llm_u_068_after_its_first_word_a_model_is_never_cut_by_this_limit() -> Tested {
    for (protocol, name, word) in words() {
        let case = format!("{protocol}: {name}");
        let mut server = Server::start(protocol, Some(WORD)).await?;
        server
            .limited(true)
            .await
            .map_err(|error| format!("{case}: {error}"))?;
        // The last second of the limit is the model's.
        server.clock.advance(ALMOST)?;
        server.pieces.send(word)?;
        server
            .limited(false)
            .await
            .map_err(|error| format!("{case}: {error}"))?;
        if name == "an open tool call" {
            server.says_begun(&case).await?;
        }
        // Then signs of life alone, for longer than the limit: the silence limit alone counts.
        server.pieces.send(": keep-alive\n\n".into())?;
        server.clock.advance(WORD)?;
        assert!(
            tokio::time::timeout(Duration::from_millis(50), server.ended())
                .await
                .is_err(),
            "{case}: the stream ended"
        );
    }
    Ok(())
}

/// A server whose own parser holds a long call back sends one empty piece for each token of it: so many are a model that
/// writes. A sign of life every five seconds makes 300 of them under the longest limit, 25 minutes.
#[tokio::test]
async fn llm_u_068_hundreds_of_held_back_pieces_are_a_word() -> Tested {
    let held = json!({});
    // Pieces with an empty text are no held-back ones, however many come.
    let empty = json!({"content": ""});
    for (pieces, piece, writes) in [
        (399, &held, false),
        (400, &held, true),
        (400, &empty, false),
    ] {
        let case = format!("{pieces} pieces {piece}");
        let mut server = Server::start(CHAT, Some(WORD)).await?;
        server.limited(true).await?;
        for _ in 0..pieces {
            server.pieces.send(chat(piece))?;
            let piece = tokio::time::timeout(PROMPT, server.stream.next()).await?;
            assert!(matches!(piece, Some(Ok(_))), "{case}: {piece:?}");
        }
        if writes {
            server
                .limited(false)
                .await
                .map_err(|error| format!("{case}: {error}"))?;
            server.says_begun(&case).await?;
            continue;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        server.clock.advance(WORD)?;
        let (_, error) = server.rest().await?;
        assert!(
            matches!(error, Some(LlmError::Timeout(TimeoutKind::FirstWord))),
            "{case}: {error:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn llm_u_068_without_a_limit_and_at_a_stop() -> Tested {
    // No limit set: the checks and titles that read an answer whole have their own.
    let server = Server::start(CHAT, None).await?;
    server.pieces.send(": keep-alive\n\n".into())?;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!server.sleeper.durations().contains(&WORD));
    // A Stop during the wait ends it at once.
    let mut server = Server::start(CHAT, Some(WORD)).await?;
    server.limited(true).await?;
    server.cancel.cancel();
    let (_, error) = server.rest().await?;
    assert!(matches!(error, Some(LlmError::Cancelled)), "{error:?}");
    server.limited(false).await?;
    Ok(())
}

#[test]
fn llm_u_068_the_cut_is_worth_another_try_and_has_its_own_code() {
    let error = LlmError::Timeout(TimeoutKind::FirstWord);
    assert!(error.retryable());
    assert_eq!(error.code(), "no_first_word");
    assert_eq!(error.to_string(), "first word timeout");
}
