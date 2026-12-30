use super::{Fixture, TestResult, liveness};
use futures::{SinkExt, StreamExt};
use secrecy::ExposeSecret;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};
use tqa_gateway::Conversation;
use tqa_types::{ClientFrame, ErrorCode, ServerFrame};

pub struct Runtime {
    pub sandbox: tqa_gateway::SandboxId,
    pub config: serde_json::Value,
    socket: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    /// The last sequence this runtime journaled through `answered`; read from the store on first use.
    journaled: Option<u64>,
}

/// Whether the journal's last choice of what is left out is `parts`.
async fn is_last_choice(
    f: &Fixture,
    conversation: &tqa_types::ConversationId,
    parts: &[tqa_types::LeftOutPart],
) -> Result<bool, Box<dyn std::error::Error>> {
    let journaled: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT frame->'event'->'parts' FROM events WHERE conversation_id::text = $1 \
         AND frame->'event'->>'type' = 'history.left_out' ORDER BY seq DESC LIMIT 1",
    )
    .bind(conversation.as_str())
    .fetch_optional(&f.pool)
    .await?;
    Ok(journaled == Some(serde_json::to_value(parts)?))
}

impl Fixture {
    pub fn forget_runtime(&self, id: &tqa_types::ConversationId) -> TestResult {
        self.credentials
            .lock()
            .map_err(|_| "credentials lock")?
            .remove(id.as_str());
        Ok(())
    }

    pub async fn runtime(
        &self,
        created: &Conversation,
    ) -> Result<Runtime, Box<dyn std::error::Error>> {
        Box::pin(self.runtime_for(&created.id)).await
    }

    /// Connects the fake runtime of the sandbox the engine now holds for `id`, with that sandbox's own token: for a
    /// sandbox the gateway made by itself (a hand-over's), whose runtime the test must register before its start
    /// deadline. It never asks the gateway for a sandbox, as [`Self::runtime_for`] does when it has no token.
    pub async fn runtime_of_sandbox(
        &self,
        id: &tqa_types::ConversationId,
    ) -> Result<Runtime, Box<dyn std::error::Error>> {
        Box::pin(self.runtime_of_sandbox_at(id, tqa_types::PROTOCOL_REVISION)).await
    }

    /// [`Self::runtime_of_sandbox`], its runtime announcing `revision`.
    pub async fn runtime_of_sandbox_at(
        &self,
        id: &tqa_types::ConversationId,
        revision: u16,
    ) -> Result<Runtime, Box<dyn std::error::Error>> {
        let token = self
            .backend
            .live_token(id)
            .await?
            .ok_or("no sandbox for the task")?;
        // The engine lists a sandbox a moment before the gateway stores its token. The real runtime dials again when
        // it is refused then; this one dials once, so it waits for the token.
        tokio::time::timeout(liveness(), async {
            while self
                .gateway
                .runtime_tokens()
                .resolve(&token, std::net::Ipv4Addr::LOCALHOST.into())
                .await?
                .is_none()
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        })
        .await
        .map_err(|_| "the sandbox's token is never stored")??;
        self.credentials
            .lock()
            .map_err(|_| "lock")?
            .insert(id.to_string(), token);
        Box::pin(self.runtime_at(id, revision)).await
    }

    /// Connects the fake runtime of a conversation known only by id (for example, one created over HTTP).
    pub async fn runtime_for(
        &self,
        id: &tqa_types::ConversationId,
    ) -> Result<Runtime, Box<dyn std::error::Error>> {
        Box::pin(self.runtime_at(id, tqa_types::PROTOCOL_REVISION)).await
    }

    /// Connects the fake runtime announcing protocol `revision`, as an older runtime image would.
    pub async fn runtime_at(
        &self,
        id: &tqa_types::ConversationId,
        revision: u16,
    ) -> Result<Runtime, Box<dyn std::error::Error>> {
        let url = self.url("/runtime/link").replacen("http:", "ws:", 1);
        let mut request = url.into_client_request()?;
        let cached = self
            .credentials
            .lock()
            .map_err(|_| "lock")?
            .get(id.as_str())
            .cloned();
        let token = if let Some(token) = cached {
            token
        } else {
            self.gateway.sandboxes().ensure(id).await?;
            let token = self
                .backend
                .token(id)
                .ok_or("manager did not create runtime token")?;
            self.credentials
                .lock()
                .map_err(|_| "lock")?
                .insert(id.to_string(), token.clone());
            token
        };
        // Like the real runtime, state the protocol revision; without it the link refuses the runtime (GW-I-050).
        request.headers_mut().insert(
            tqa_types::PROTOCOL_REVISION_HEADER,
            revision.to_string().parse()?,
        );
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {}", token.expose_secret()).parse()?,
        );
        let (socket, _) =
            tokio::time::timeout(liveness(), tokio_tungstenite::connect_async(request)).await??;
        tokio::time::timeout(liveness(), async {
            while !self.gateway.readiness().is_ready(id).await {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        let (_, sandbox) = self
            .gateway
            .runtime_tokens()
            .resolve(&token, std::net::Ipv4Addr::LOCALHOST.into())
            .await?
            .ok_or("missing runtime binding")?;
        let mut runtime = Runtime {
            sandbox,
            socket,
            config: serde_json::Value::Null,
            journaled: None,
        };
        runtime.config = serde_json::from_str(&runtime.text().await?)?;
        // An error, not a panic: a test that dials a sandbox being retired (GW-I-251) tries again. The whole frame is
        // named, so a refusal says why (its code and message), not only that it was one.
        if runtime.config["type"] != "session.config" {
            return Err(format!(
                "configuration must precede every action, got {}",
                runtime.config
            )
            .into());
        }
        Ok(runtime)
    }
}

impl Runtime {
    /// The next action; a turn is answered as a real runtime answers a short one (#313): it journals the message, then
    /// its run's start and end, and before them a choice it carried that is new (RT-I-100). The gateway sends a task's next turn only once a lifecycle event after the last one shows
    /// it was taken, and holds turns while a run goes, so a runtime that takes a turn and journals nothing would hold
    /// every later one back for 3 x `io_timeout`.
    pub async fn answered(
        &mut self,
        f: &Fixture,
        conversation: &tqa_types::ConversationId,
    ) -> Result<ClientFrame, Box<dyn std::error::Error>> {
        let action = self.action().await?;
        self.answer(f, conversation, action).await
    }

    /// Answers an action already taken as `answered` does: a turn gets its message, run start and run end journaled.
    pub async fn answer(
        &mut self,
        f: &Fixture,
        conversation: &tqa_types::ConversationId,
        action: ClientFrame,
    ) -> Result<ClientFrame, Box<dyn std::error::Error>> {
        if let ClientFrame::UserMessage {
            text,
            attachments,
            left_out,
            ..
        } = &action
        {
            let mut last = if let Some(last) = self.journaled {
                last
            } else {
                let stored: Option<i64> = sqlx::query_scalar(
                    "SELECT MAX(seq) FROM events WHERE conversation_id = $1::uuid",
                )
                .bind(conversation.as_str())
                .fetch_one(&f.pool)
                .await?;
                u64::try_from(stored.unwrap_or(0))?
            };
            let event = |seq: u64, run_id: Option<tqa_types::RunId>, event| ServerFrame::Event {
                seq: seq.into(),
                run_id,
                step: None,
                ts: "2026-01-01T00:00:00Z".into(),
                event,
            };
            // As the real one: a choice that isn't the journal's last stands right before the message that carried it.
            if let Some(parts) = left_out
                && !is_last_choice(f, conversation, parts).await?
            {
                last += 1;
                let parts = parts.clone();
                let choice = tqa_types::Event::HistoryLeftOut { parts };
                self.send(&event(last, None, choice)).await?;
            }
            let message = last + 1;
            let run: tqa_types::RunId = format!("r-{message}").parse()?;
            for frame in [
                event(
                    message,
                    None,
                    tqa_types::Event::MessageUser {
                        text: text.clone(),
                        attachments: attachments.clone(),
                        lead_brief: None,
                        team_wake: None,
                        channel_wake: None,
                        origin: None,
                    },
                ),
                event(
                    message + 1,
                    Some(run.clone()),
                    tqa_types::Event::RunStarted {
                        run_id: run.clone(),
                    },
                ),
                event(
                    message + 2,
                    Some(run.clone()),
                    tqa_types::Event::RunCompleted {
                        run_id: run.clone(),
                    },
                ),
            ] {
                self.send(&frame).await?;
            }
            self.journaled = Some(message + 2);
            f.until_sequence(conversation, message + 2).await?;
        }
        Ok(action)
    }

    pub async fn pong(&mut self) -> TestResult {
        self.socket.send(Message::Pong(Vec::new().into())).await?;
        self.roundtrip().await
    }

    pub async fn answer_ping(&mut self) -> TestResult {
        match tokio::time::timeout(liveness(), self.socket.next())
            .await?
            .ok_or("runtime closed")??
        {
            Message::Ping(bytes) => self.socket.send(Message::Pong(bytes)).await?,
            other => return Err(format!("expected ping, received {other:?}").into()),
        }
        self.roundtrip().await
    }

    pub async fn roundtrip(&mut self) -> TestResult {
        self.socket.send(Message::Ping(Vec::new().into())).await?;
        tokio::time::timeout(liveness(), async {
            loop {
                match self.socket.next().await.ok_or("runtime closed")?? {
                    Message::Pong(_) => return Ok(()),
                    Message::Ping(bytes) => self.socket.send(Message::Pong(bytes)).await?,
                    other => return Err(format!("expected pong, received {other:?}").into()),
                }
            }
        })
        .await?
    }

    /// Sends `frame` as a live runtime does, first answering every ping the gateway already sent: a sender that never
    /// reads would miss its pong deadline (90 s) and lose the link mid-run (PERF-002's long bursts).
    pub async fn send_live(&mut self, frame: &ServerFrame) -> TestResult {
        while let Some(message) = futures::FutureExt::now_or_never(self.socket.next()).flatten() {
            match message? {
                Message::Ping(bytes) => self.socket.send(Message::Pong(bytes)).await?,
                Message::Pong(_) => {}
                other => return Err(format!("unexpected frame while sending: {other:?}").into()),
            }
        }
        self.send(frame).await
    }

    pub async fn send(&mut self, frame: &ServerFrame) -> TestResult {
        tokio::time::timeout(
            liveness(),
            self.socket
                .send(Message::Text(serde_json::to_string(frame)?.into())),
        )
        .await??;
        Ok(())
    }

    /// Sends a frame as it is written, for one that the types would refuse.
    pub async fn send_json(&mut self, frame: &serde_json::Value) -> TestResult {
        tokio::time::timeout(
            liveness(),
            self.socket.send(Message::Text(frame.to_string().into())),
        )
        .await??;
        Ok(())
    }

    async fn text(&mut self) -> Result<String, Box<dyn std::error::Error>> {
        tokio::time::timeout(liveness(), async {
            loop {
                match self.socket.next().await.ok_or("link ended")?? {
                    Message::Text(text) => return Ok(text.to_string()),
                    Message::Ping(bytes) => self.socket.send(Message::Pong(bytes)).await?,
                    Message::Pong(_) => (),
                    _ => return Err("unexpected runtime frame".into()),
                }
            }
        })
        .await?
    }

    /// The next action if one arrives within `wait`; `None` otherwise (the link stays usable).
    pub async fn try_action(
        &mut self,
        wait: std::time::Duration,
    ) -> Result<Option<ClientFrame>, Box<dyn std::error::Error>> {
        loop {
            let Ok(next) = tokio::time::timeout(wait, self.socket.next()).await else {
                return Ok(None);
            };
            match next.ok_or("link ended")?? {
                Message::Text(text) => return Ok(Some(ClientFrame::parse(text.as_bytes())?)),
                Message::Ping(bytes) => self.socket.send(Message::Pong(bytes)).await?,
                Message::Pong(_) => (),
                _ => return Err("unexpected runtime frame".into()),
            }
        }
    }

    pub async fn action(&mut self) -> Result<ClientFrame, Box<dyn std::error::Error>> {
        Ok(ClientFrame::parse(self.text().await?.as_bytes())?)
    }
    pub async fn error(&mut self) -> Result<ErrorCode, Box<dyn std::error::Error>> {
        match ServerFrame::parse(self.text().await?.as_bytes())? {
            ServerFrame::Error { code, .. } => Ok(code),
            _ => Err("expected classified runtime error".into()),
        }
    }
    /// Closes the link from the runtime's side, as a leaving runtime does.
    pub async fn close(&mut self) -> TestResult {
        tokio::time::timeout(liveness(), self.socket.close(None)).await??;
        Ok(())
    }
    pub async fn closed(&mut self) -> TestResult {
        let next = tokio::time::timeout(liveness(), self.socket.next()).await?;
        assert!(
            matches!(next, None | Some(Ok(Message::Close(_)))),
            "expected the gateway to close the link, received {next:?}"
        );
        Ok(())
    }
}

/// The turn the runtime must be given: it may take up to [`liveness`] under load, and how long it took is printed, so
/// that a real delay of the gateway shows. A cancel isn't one; the end of its link is none.
#[allow(
    clippy::print_stderr,
    reason = "how long an expected turn took shows in the test's output"
)]
pub async fn expected_turn(runtime: &mut Runtime) -> Option<String> {
    let started = std::time::Instant::now();
    loop {
        let left = liveness().saturating_sub(started.elapsed());
        if left.is_zero() {
            eprintln!("expected turn: none within {:?}", liveness());
            return None;
        }
        match runtime.try_action(left).await {
            Ok(Some(ClientFrame::UserMessage { text, .. })) => {
                eprintln!("expected turn after {:?}", started.elapsed());
                return Some(text);
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                eprintln!("expected turn: none after {:?}", started.elapsed());
                return None;
            }
        }
    }
}
