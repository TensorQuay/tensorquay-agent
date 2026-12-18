//! GW-U-261: a channel message's event as it goes over the wire.
use super::event;
use axum::response::{IntoResponse, Sse};
use std::convert::Infallible;
use tqa_types::ChannelMessage;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn gw_u_261_a_message_goes_out_with_its_id_before_its_data() -> TestResult {
    let mut message = serde_json::json!({
        "seq": 12,
        "ts": "2026-12-16T00:00:00Z",
        "author": {
            "kind": "user",
            "id": "0195d8c0-0000-7000-8000-000000000001",
            "name": "Ana",
        },
        "body": {"type": "text", "text": "Two lines,\nin one message."},
    });
    let parsed: ChannelMessage = serde_json::from_value(message.clone())?;
    let sent = event(&parsed).ok_or("no event")?;
    let response = Sse::new(futures::stream::iter([Ok::<_, Infallible>(sent)])).into_response();
    let bytes = axum::body::to_bytes(response.into_body(), 4096).await?;
    let text = std::str::from_utf8(&bytes)?;
    let data = text
        .strip_prefix("id: 12\ndata: ")
        .and_then(|rest| rest.strip_suffix("\n\n"))
        .ok_or_else(|| format!("another order: {text}"))?;
    // One line of data: the page reads an event by its two lines.
    assert!(!data.contains('\n'));
    message["type"] = "channel.message".into();
    assert_eq!(serde_json::from_str::<serde_json::Value>(data)?, message);
    Ok(())
}
