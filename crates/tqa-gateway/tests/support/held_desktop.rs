//! A Desktop task and a person who takes its screen over (ADR-0039 section 6): the viewer, the runtime's bridge to it, and
//! who holds the screen.
use crate::support::{Fixture, TestResult};
use futures::SinkExt;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use tqa_types::ConversationId;
use uuid::Uuid;

/// A Desktop template, and `conversation` bound to it.
pub(crate) async fn desktop(f: &Fixture, conversation: &ConversationId) -> TestResult {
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

pub(crate) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The task's screen, opened as its page does.
pub(crate) async fn viewer(
    f: &Fixture,
    id: &ConversationId,
    cookie: &str,
) -> Result<Socket, Box<dyn std::error::Error>> {
    let mut request = f
        .url(&format!("/api/v1/conversations/{id}/screen"))
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert("cookie", cookie.parse()?);
    request.headers_mut().insert("origin", f.origin().parse()?);
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}

/// The runtime's bridge dial for the task's screen.
pub(crate) async fn bridge(
    f: &Fixture,
    id: &ConversationId,
) -> Result<Socket, Box<dyn std::error::Error>> {
    use secrecy::ExposeSecret;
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

/// Reads control frames until one names `holder`.
pub(crate) async fn until_holder(page: &mut Socket, holder: &str) -> TestResult {
    use futures::StreamExt;
    tokio::time::timeout(crate::support::liveness_times(4), async {
        while let Some(message) = page.next().await {
            if names_holder(&message?, holder)? {
                return Ok(());
            }
        }
        Err::<(), Box<dyn std::error::Error>>("the screen closed".into())
    })
    .await?
}

/// Whether `message` is a control frame naming `holder`.
fn names_holder(message: &Message, holder: &str) -> Result<bool, Box<dyn std::error::Error>> {
    let Message::Text(text) = message else {
        return Ok(false);
    };
    let value: serde_json::Value = serde_json::from_str(text)?;
    Ok(value["type"] == "control" && value["holder"] == holder)
}

/// The person takes over `id`'s screen: the page that holds it, and the runtime's bridge, kept open by the caller.
pub(crate) async fn taken_over(
    f: &Fixture,
    id: &ConversationId,
    cookie: &str,
) -> Result<(Socket, Socket), Box<dyn std::error::Error>> {
    let mut page = viewer(f, id, cookie).await?;
    let bridge = bridge(f, id).await?;
    page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
        .await?;
    until_holder(&mut page, "you").await?;
    Ok((page, bridge))
}
