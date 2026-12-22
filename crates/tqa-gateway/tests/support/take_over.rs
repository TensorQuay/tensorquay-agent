//! A desktop task taken over through its viewer socket, with a fake bridge standing in for the runtime's (ADR-0039
//! section 6): for the tests of how a Take over ends and what its notice says (GW-I-500, GW-I-502).
#![allow(
    dead_code,
    reason = "each of the two test files uses its own share of these"
)]
use crate::support::{Fixture, TestResult, liveness, runtime::Runtime};
use futures::{SinkExt as _, StreamExt as _};
use secrecy::ExposeSecret as _;
use serde_json::Value;
use std::time::Duration;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};
use tqa_types::ConversationId;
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

/// Opens the viewer socket as the page does.
pub async fn viewer(f: &Fixture, id: &ConversationId, cookie: &str) -> Result<Socket> {
    let mut request = f
        .url(&format!("/api/v1/conversations/{id}/screen"))
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert("cookie", cookie.parse()?);
    request.headers_mut().insert("origin", f.origin().parse()?);
    Ok(tokio_tungstenite::connect_async(request).await?.0)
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

/// The next frame within `wait`, past pings.
pub async fn next_within(socket: &mut Socket, wait: Duration) -> Result<Message> {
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

/// The next text frame within `wait`, parsed.
pub async fn text_within(socket: &mut Socket, wait: Duration) -> Result<Value> {
    match next_within(socket, wait).await? {
        Message::Text(text) => Ok(serde_json::from_str(&text)?),
        other => Err(format!("expected a text frame, got {other:?}").into()),
    }
}

/// Who holds the screen, by the next control frame.
pub async fn holder(socket: &mut Socket) -> Result<String> {
    let value = text_within(socket, liveness()).await?;
    assert_eq!(value["type"], "control", "{value}");
    Ok(value["holder"].as_str().ok_or("holder")?.to_owned())
}

/// The close code and reason the socket gets next, within `wait`.
pub async fn closed_within(socket: &mut Socket, wait: Duration) -> Result<(u16, String)> {
    loop {
        match next_within(socket, wait).await? {
            Message::Close(Some(frame)) => {
                return Ok((u16::from(frame.code), frame.reason.to_string()));
            }
            Message::Text(_) | Message::Binary(_) => {}
            other => return Err(format!("expected a close, got {other:?}").into()),
        }
    }
}

/// A desktop task with no run going, whose person holds its screen: their page, its bridge, and the runtime.
pub struct Held {
    pub runtime: Runtime,
    pub page: Socket,
    pub bridge: Socket,
}

/// Takes over `id`'s screen as `cookie`'s person, with no run to cancel: control comes at once (GW-I-230).
pub async fn take_over(f: &Fixture, id: &ConversationId, cookie: &str) -> Result<Held> {
    desktop(f, id).await?;
    let runtime = f.runtime_for(id).await?;
    let mut page = viewer(f, id, cookie).await?;
    let bridge = bridge(f, id).await?;
    assert_eq!(holder(&mut page).await?, "none");
    page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
        .await?;
    assert_eq!(holder(&mut page).await?, "you");
    Ok(Held {
        runtime,
        page,
        bridge,
    })
}

/// `id`'s hand-backs, oldest first: how each ended, why, and whether it has a length.
pub async fn hand_backs(
    f: &Fixture,
    id: &ConversationId,
) -> Result<Vec<(String, Option<String>, bool)>> {
    let rows: Vec<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT ended, ended_why, seconds FROM screen_notices \
         WHERE conversation_id = $1 AND kind = 'screen.handed_back' ORDER BY at, id",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_all(&f.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(ended, why, seconds)| (ended, why, seconds.is_some()))
        .collect())
}

/// Waits until `id` has `count` hand-backs, and gives them.
pub async fn until_hand_backs(
    f: &Fixture,
    id: &ConversationId,
    count: usize,
    wait: Duration,
) -> Result<Vec<(String, Option<String>, bool)>> {
    let until = tokio::time::Instant::now() + wait;
    loop {
        let found = hand_backs(f, id).await?;
        if found.len() >= count || tokio::time::Instant::now() >= until {
            return Ok(found);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// One hand-back as [`hand_backs`] gives it.
pub fn ended(cause: &str, why: Option<&str>) -> (String, Option<String>, bool) {
    (cause.to_owned(), why.map(str::to_owned), cause != "restart")
}
