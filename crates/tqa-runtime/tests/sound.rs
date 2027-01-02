//! RT-I-104: a voice message attached to a turn reaches the model through the runtime and the relay, on a model that
//! hears; on any other the model reads one sentence that says why not and what the person can do.
#[path = "support/fixture.rs"]
mod support;
use serde_json::{Value, json};
use support::*;
use tqa_types::ClientFrame;

/// Opus in Ogg, two seconds long, as a messaging app saves a voice message.
fn voice() -> Vec<u8> {
    let page = |position: u64, body: &[u8]| {
        let mut page = b"OggS\0\0".to_vec();
        page.extend(position.to_le_bytes());
        page.extend([0; 13]);
        page.extend(body);
        page
    };
    [page(0, b"OpusHead\x01\x01"), page(96_000, b"runtime-voice")].concat()
}

/// Runs one turn with the voice message attached and returns the content of the person's message as the model got it.
async fn content(hearing: Option<bool>) -> Result<Value, Box<dyn std::error::Error>> {
    let f = Fixture::new(vec![answer()]).await?;
    let mut session = serde_json::to_value(session()?)?;
    session["route"]["protocol"] = json!("openai_responses");
    if let Some(hearing) = hearing {
        session["route"]["hearing"] = json!(hearing);
    }
    f.gateway
        .set_session(ClientFrame::parse(&serde_json::to_vec(&session)?)?)?;
    f.gateway.set_bound(true);
    let uploads = f.directory.path().join("workspace/uploads");
    std::fs::create_dir(&uploads)?;
    std::fs::write(uploads.join("voice.ogg"), voice())?;
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway
        .send(ClientFrame::UserMessage {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            left_out: None,
            origin: None,
            text: "what is said in this voice message?".into(),
            attachments: vec!["uploads/voice.ogg".into()],
            host_keys: Vec::new(),
        })
        .await?;
    f.wait_event("run.completed").await?;
    stop(shutdown, task).await?;
    let requests = f.gateway.model_requests();
    assert_eq!(requests.len(), 1);
    let input = requests[0].body["input"].as_array().ok_or("input")?;
    let message = input
        .iter()
        .rev()
        .find(|item| item["role"] == "user")
        .ok_or("no user message")?;
    Ok(message["content"].clone())
}

// TEST: RT-I-104
#[tokio::test]
async fn rt_i_104_a_voice_message_reaches_a_model_that_hears() -> TestResult {
    let content = content(Some(true)).await?;
    let parts = content.as_array().ok_or("content is not an array")?;
    assert_eq!(parts.len(), 2, "{content}");
    assert_eq!(parts[0]["type"], "input_text");
    assert_eq!(parts[1]["type"], "input_audio");
    let url = parts[1]["audio_url"].as_str().ok_or("audio_url")?;
    assert!(url.starts_with("data:audio/ogg;base64,T2dnUw"), "{url}");
    Ok(())
}

// TEST: RT-I-104
#[tokio::test]
async fn rt_i_104_any_other_model_reads_why_it_hears_nothing() -> TestResult {
    for hearing in [None, Some(false)] {
        let content = content(hearing).await?;
        let text = content.as_str().ok_or("content is not text alone")?;
        assert!(
            text.contains(
                "[Sound not sent, data only: \"/workspace/uploads/voice.ogg\": this model isn't set to hear"
            ) && text.contains("Settings > Models"),
            "{text}"
        );
    }
    Ok(())
}
