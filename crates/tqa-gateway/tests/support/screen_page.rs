//! The Screen panel's viewer socket and the fake bridge standing in for the runtime's (ADR-0039 sections 5 and 6): the
//! helpers of the viewer route's tests and of the held screen's wait for a new bridge (GW-I-217 to GW-I-220, GW-I-502).
#![allow(
    dead_code,
    reason = "each of the two test files uses its own share of these"
)]
use crate::support::{Fixture, TestResult, liveness};
use futures::{SinkExt as _, StreamExt as _};
use secrecy::ExposeSecret as _;
use serde_json::Value;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A Desktop template, and `conversation` bound to it.
pub async fn desktop(f: &Fixture, conversation: &ConversationId) -> TestResult {
    sqlx::query("INSERT INTO templates (name,display_name,image,capabilities,is_default,version,last_set_by) VALUES ('desktop','Desktop',$1,'{shell,browser,desktop}',false,1,'admin') ON CONFLICT (name) DO NOTHING")
        .bind(format!("sha256:{}", "4".repeat(64)))
        .execute(&f.pool)
        .await?;
    sqlx::query("UPDATE conversations SET template='desktop' WHERE id=$1")
        .bind(Uuid::parse_str(conversation.as_str())?)
        .execute(&f.pool)
        .await?;
    Ok(())
}

/// Opens the viewer socket as a page would, with `cookie` and `origin`.
pub async fn viewer(
    f: &Fixture,
    id: &str,
    cookie: &str,
    origin: &str,
) -> std::result::Result<Socket, tokio_tungstenite::tungstenite::Error> {
    let mut request = f
        .url(&format!("/api/v1/conversations/{id}/screen"))
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert(
        "cookie",
        cookie
            .parse()
            .map_err(|_| tokio_tungstenite::tungstenite::Error::ConnectionClosed)?,
    );
    request.headers_mut().insert(
        "origin",
        origin
            .parse()
            .map_err(|_| tokio_tungstenite::tungstenite::Error::ConnectionClosed)?,
    );
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}

/// The next frame, past pings.
pub async fn next(socket: &mut Socket) -> Result<Message> {
    next_within(socket, liveness()).await
}

/// [`next`] with its own bound, for a frame due later than [`liveness`] allows.
pub async fn next_within(socket: &mut Socket, wait: std::time::Duration) -> Result<Message> {
    tokio::time::timeout(wait, async {
        loop {
            match socket.next().await.ok_or("ended")?? {
                Message::Ping(_) | Message::Pong(_) => {}
                other => return Ok::<_, Box<dyn std::error::Error>>(other),
            }
        }
    })
    .await?
}

/// The close code and reason a refused viewer gets.
pub async fn closed(socket: &mut Socket) -> Result<(u16, String)> {
    match next(socket).await? {
        Message::Close(Some(frame)) => Ok((u16::from(frame.code), frame.reason.to_string())),
        other => Err(format!("expected a close, got {other:?}").into()),
    }
}

/// The control frame: who holds the screen.
pub async fn holder(socket: &mut Socket) -> Result<String> {
    match next(socket).await? {
        Message::Text(text) => {
            let value: Value = serde_json::from_str(&text)?;
            assert_eq!(value["type"], "control", "{value}");
            Ok(value["holder"].as_str().ok_or("holder")?.to_owned())
        }
        other => Err(format!("expected a control frame, got {other:?}").into()),
    }
}

/// The next control frame, whole.
pub async fn control(socket: &mut Socket) -> Result<Value> {
    control_within(socket, liveness()).await
}

/// [`control`] with its own bound.
pub async fn control_within(socket: &mut Socket, wait: std::time::Duration) -> Result<Value> {
    match next_within(socket, wait).await? {
        Message::Text(text) => {
            let value: Value = serde_json::from_str(&text)?;
            assert_eq!(value["type"], "control", "{value}");
            Ok(value)
        }
        other => Err(format!("expected a control frame, got {other:?}").into()),
    }
}

/// The cancelled run `r-1` ends (sequence 2), then the runtime's run-end reset is over.
pub async fn cancelled_and_reset(
    f: &Fixture,
    runtime: &mut crate::support::runtime::Runtime,
    id: &ConversationId,
) -> TestResult {
    runtime
        .send(&ServerFrame::Event {
            seq: 2.into(),
            run_id: Some("r-1".parse()?),
            step: None,
            ts: "2026-10-05T12:00:01Z".into(),
            event: Event::RunCancelled {
                run_id: "r-1".parse()?,
                cause: None,
            },
        })
        .await?;
    f.until_sequence(id, 2).await?;
    runtime
        .send(&ServerFrame::ScreenReset {
            ok: true,
            ready: true,
            kept: false,
        })
        .await?;
    Ok(())
}

/// A task on the Desktop with run `r-1` active, a viewer with its bridge, and the viewer's Take over pressed.
pub async fn pressed_during_a_run(
    f: &Fixture,
) -> Result<(
    crate::support::runtime::Runtime,
    ConversationId,
    Socket,
    Socket,
)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    desktop(f, &task.id).await?;
    let mut runtime = f.runtime(&task).await?;
    runtime
        .send(&ServerFrame::Event {
            seq: 1.into(),
            run_id: Some("r-1".parse()?),
            step: None,
            ts: "2026-10-05T12:00:00Z".into(),
            event: Event::RunStarted {
                run_id: "r-1".parse()?,
            },
        })
        .await?;
    f.until_sequence(&task.id, 1).await?;
    let mut page = viewer(f, task.id.as_str(), &cookie, f.origin()).await?;
    let bridge = bridge(f, &task.id).await?;
    assert_eq!(holder(&mut page).await?, "none");
    page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
        .await?;
    assert_eq!(
        runtime.action().await?,
        ClientFrame::RunCancel {
            run_id: "r-1".parse()?
        }
    );
    Ok((runtime, task.id, page, bridge))
}

/// Dials the bridge as the runtime does; the socket once paired.
pub async fn bridge(f: &Fixture, id: &ConversationId) -> Result<Socket> {
    let token = f.backend.token(id).ok_or("a runtime token")?;
    let mut request = f
        .url("/runtime/screen")
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {}", token.expose_secret()).parse()?,
    );
    Ok(tokio::time::timeout(
        crate::support::liveness_times(4),
        tokio_tungstenite::connect_async(request),
    )
    .await??
    .0)
}

/// Through the RFB 3.8 handshake on both sides of the relay.
pub async fn handshake(page: &mut Socket, sandbox: &mut Socket) -> TestResult {
    page.send(Message::Binary(b"RFB 003.008\n\x01\x00".to_vec().into()))
        .await?;
    assert_eq!(
        binary(sandbox).await?,
        b"RFB 003.008\n\x01\x01",
        "passed, the session forced shared"
    );
    Ok(())
}

pub async fn binary(socket: &mut Socket) -> Result<Vec<u8>> {
    match next(socket).await? {
        Message::Binary(bytes) => Ok(bytes.to_vec()),
        other => Err(format!("expected bytes, got {other:?}").into()),
    }
}

pub const KEY: [u8; 8] = [4, 1, 0, 0, 0, 0, 0, 0x61];
pub const PASTE: [u8; 10] = [6, 0, 0, 0, 0, 0, 0, 2, b'h', b'i'];
pub const UPDATE: [u8; 10] = [3, 1, 0, 0, 0, 0, 5, 0, 3, 32];
