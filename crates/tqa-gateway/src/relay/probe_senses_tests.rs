//! GW-U-314: the check's picture and beeps, asked on a route that says its model sees or hears.
use super::super::{
    probe::{Check, Observation},
    probe_tests::{NONCE, TestResult, good, limiter, probe, route, start_model, usage},
};
use super::*;
use serde_json::{Value, json};
use tqa_testkit::{Script, Scripted};

fn seed() -> usize {
    NONCE.bytes().map(usize::from).sum()
}

fn says(text: &str) -> Script {
    Script::new(vec![Scripted::Text(text.into()), usage()])
}

/// The check on a route with `extra`, whose model works for tasks and then answers `answers`; with it, the requests.
async fn check(
    protocol: &str,
    extra: &str,
    answers: Vec<Script>,
) -> Result<(Observation, Vec<Value>), Box<dyn std::error::Error>> {
    let mut scripts = good();
    // Messages has no strict-string step.
    scripts.truncate(if protocol == "anthropic_messages" {
        2
    } else {
        3
    });
    let before = scripts.len();
    scripts.extend(answers);
    let server = start_model(scripts).await?;
    let route = route(protocol, server.base_url(), extra)?;
    let observed = probe(&route, limiter(&route)).await?;
    let requests = server.requests().split_off(before);
    server.shutdown().await?;
    Ok((
        observed,
        requests.into_iter().map(|request| request.body).collect(),
    ))
}

fn right_colours() -> String {
    let (left, right) = colours(seed());
    format!("{} and {}", left.0, right.0)
}

fn code(observed: &Observation) -> Option<&'static str> {
    observed.failure.as_ref().map(|failure| failure.code)
}

// TEST: GW-U-314
#[tokio::test]
async fn gw_u_314_a_model_that_sees_and_hears_is_verified_on_every_protocol() -> TestResult {
    for protocol in ["openai_chat", "openai_responses", "anthropic_messages"] {
        let hears = protocol != "anthropic_messages";
        let extra = if hears {
            "vision=true\nhearing=true\n"
        } else {
            "vision=true\n"
        };
        let mut answers = vec![says(&right_colours())];
        if hears {
            answers.push(says(&beep_count(seed()).to_string()));
        }
        let (observed, requests) = check(protocol, extra, answers).await?;
        assert!(observed.ok, "{protocol}: {observed:?}");
        assert!(observed.warnings.is_empty(), "{protocol}: {observed:?}");
        let stored = serde_json::to_value(&observed)?;
        assert_eq!(stored["pictures"], json!("passed"), "{protocol}");
        assert_eq!(stored.get("sound"), hears.then(|| json!("passed")).as_ref());
        // One request each, with the bytes in it, and nothing but the question.
        assert_eq!(requests.len(), if hears { 2 } else { 1 }, "{protocol}");
        assert!(
            requests[0].to_string().contains("iVBORw0KGgo"),
            "{protocol}"
        );
        if hears {
            assert!(requests[1].to_string().contains("UklGR"), "{protocol}");
        }
        for request in &requests {
            assert!(request.get("tools").is_none(), "{protocol}");
        }
    }
    Ok(())
}

// TEST: GW-U-314
#[tokio::test]
async fn gw_u_314_a_server_that_leaves_the_picture_or_the_sound_out_is_never_verified() -> TestResult
{
    let count = beep_count(seed());
    let (left, right) = colours(seed());
    // "none", a guess, the colours the wrong way round, and one colour of the two.
    for answer in [
        "none".to_owned(),
        "I see a cat.".to_owned(),
        format!("{} and {}", right.0, left.0),
        left.0.to_owned(),
    ] {
        let extra = "vision=true\nhearing=true\n";
        let (observed, requests) = check("openai_chat", extra, vec![says(&answer)]).await?;
        assert_eq!(code(&observed), Some("pictures_not_seen"), "{answer}");
        assert!(!observed.ok);
        assert_eq!(observed.senses.pictures, Some(Check::Failed));
        assert_eq!(
            observed.senses.sound,
            Some(Check::NotRun),
            "not asked any more"
        );
        assert_eq!(requests.len(), 1);
        // The rest of the check stands: tasks in text work.
        assert_eq!(observed.round_trip, Check::Passed);
        let failure = observed.failure.ok_or("failure")?;
        assert_eq!(failure.detail.as_deref(), Some(answer.as_str()));
    }
    for answer in [
        "none".to_owned(),
        (count + 1).to_string(),
        format!("{count} or {}", count + 1),
    ] {
        let (observed, _) =
            check("openai_responses", "hearing=true\n", vec![says(&answer)]).await?;
        assert_eq!(code(&observed), Some("sound_not_heard"), "{answer}");
        assert!(!observed.ok);
        assert_eq!(observed.senses.sound, Some(Check::Failed));
        assert_eq!(observed.senses.pictures, None);
    }
    Ok(())
}

// TEST: GW-U-314
/// Right answers in more words than were asked for.
#[tokio::test]
async fn gw_u_314_a_right_answer_in_a_sentence_passes() -> TestResult {
    let ((left, right), count) = (colours(seed()), beep_count(seed()));
    let (left, right) = (left.0, right.0);
    let answers = vec![
        says(&format!(
            "The left half is {left} and the right half is {right}: {left}, {right}."
        )),
        says(&format!("There are {count} beeps in the one sound.")),
    ];
    let (observed, _) = check("openai_responses", "vision=true\nhearing=true\n", answers).await?;
    assert!(observed.ok, "{observed:?}");
    // The pair and then another way round is a guess.
    let guess = says(&format!("{left} and {right}, or {right} and {left}"));
    let (observed, _) = check("openai_responses", "vision=true\n", vec![guess]).await?;
    assert_eq!(code(&observed), Some("pictures_not_seen"));
    assert_eq!(counted("one"), None);
    Ok(())
}

// TEST: GW-U-314
#[tokio::test]
async fn gw_u_314_a_server_that_refuses_the_sound_says_so_in_its_own_words() -> TestResult {
    let refused = Script::new(vec![Scripted::Status {
        code: 400,
        body: r#"{"error":{"message":"audio input is not supported"}}"#.into(),
        retry_after: None,
    }]);
    let (observed, _) = check("openai_chat", "hearing=true\n", vec![refused]).await?;
    let failure = observed.failure.as_ref().ok_or("failure")?;
    assert_eq!(
        (failure.code, failure.status),
        ("upstream_error", Some(400))
    );
    assert!(
        failure
            .excerpt
            .as_deref()
            .is_some_and(|words| words.contains("audio input is not supported")),
        "{failure:?}"
    );
    assert_eq!(observed.senses.sound, Some(Check::Failed));
    Ok(())
}

// TEST: GW-U-314
/// Some servers begin the answer and refuse inside it: word for word what a hosted model sent on 25 Dec 2026 for a picture
/// it couldn't read. The administrator reads the server's words as for a refusal with a status.
#[tokio::test]
async fn gw_u_314_a_refusal_inside_the_stream_says_so_in_the_servers_own_words() -> TestResult {
    let event = r#"{"type":"error","error":{"message":"input_image image_url could not parse image: unexpected end of file","type":"invalid_request_error","param":null,"code":null}}"#;
    let refused = Script::new(vec![Scripted::RawJson(event.into())]);
    let (observed, _) = check("openai_responses", "vision=true\n", vec![refused]).await?;
    let failure = observed.failure.as_ref().ok_or("failure")?;
    assert_eq!((failure.code, failure.status), ("upstream_error", None));
    assert_eq!(
        failure.excerpt.as_deref(),
        Some("input_image image_url could not parse image: unexpected end of file")
    );
    assert_eq!(
        failure.detail.as_deref(),
        Some("protocol error: model error: invalid_request_error")
    );
    assert_eq!(observed.senses.pictures, Some(Check::Failed));
    // Without words of its own it is still the server's refusal, not an answer the check couldn't read.
    let event = r#"{"type":"error","error":{"type":"invalid_request_error"}}"#;
    let refused = Script::new(vec![Scripted::RawJson(event.into())]);
    let (observed, _) = check("openai_responses", "vision=true\n", vec![refused]).await?;
    let failure = observed.failure.as_ref().ok_or("failure")?;
    assert_eq!(
        (failure.code, failure.excerpt.as_deref()),
        ("upstream_error", None)
    );
    Ok(())
}

// TEST: GW-U-314
#[tokio::test]
async fn gw_u_314_a_route_that_says_neither_is_asked_neither() -> TestResult {
    let (observed, requests) = check("openai_chat", "", vec![]).await?;
    assert!(observed.ok && requests.is_empty(), "{observed:?}");
    let stored = serde_json::to_value(&observed)?;
    assert!(stored.get("pictures").is_none() && stored.get("sound").is_none());
    Ok(())
}

// TEST: GW-U-314
#[test]
fn gw_u_314_every_value_gives_two_colours_and_a_count_an_answer_can_name() {
    for seed in 0..500 {
        let (left, right) = colours(seed);
        assert_ne!(left.0, right.0, "{seed}");
        let answer = format!("{}, {}.", left.0.to_uppercase(), right.0);
        assert_eq!(named(&answer), [left.0, right.0]);
        assert!((2..=5).contains(&beep_count(seed)), "{seed}");
    }
    assert_eq!(counted("There are three beeps."), Some(3));
    assert_eq!(counted("**4**"), Some(4));
    assert_eq!(counted("4 beeps (four)"), Some(4));
    assert_eq!(counted("none"), None);
    assert_eq!(counted("3 or 4"), None);
    assert!(named("none").is_empty());
}

// TEST: GW-U-314
#[test]
fn gw_u_314_the_picture_and_the_sound_are_whole_files() {
    // The checksum values are the ones the PNG and zlib specifications give for these bytes.
    assert_eq!(crc(b"IEND"), 0xAE42_6082);
    assert_eq!(adler(b"Wikipedia"), 0x11E6_0398);
    let png = halves([1, 2, 3], [4, 5, 6]);
    assert_eq!(ImageMediaType::from_header(&png), Some(ImageMediaType::Png));
    assert_eq!(&png[37..47], b"PLTE\x01\x02\x03\x04\x05\x06");
    assert!(png.ends_with(b"IEND\xAE\x42\x60\x82"));
    let wav = beeps(3);
    assert_eq!(AudioMediaType::from_header(&wav), Some(AudioMediaType::Wav));
    // 4,800 samples of silence, then three times 9,600, at 16,000 a second: 2.1 s.
    assert_eq!(wav.len(), 44 + 2 * (4_800 + 3 * 9_600));
    assert_eq!(AudioMediaType::Wav.seconds(&wav), 3);
}
