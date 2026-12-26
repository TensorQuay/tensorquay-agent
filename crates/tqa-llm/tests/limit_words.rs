//! LLM-U-062: a provider's rate limit (429) and an outage that asks for a wait (503 with Retry-After) keep the provider's
//! own words, cleaned as any other HTTP failure's, and the words change nothing else. The gateway's own answers carry none.

#[allow(
    dead_code,
    reason = "This suite makes its provider itself and calls no tool."
)]
#[path = "fixtures/http.rs"]
mod fixtures;
#[allow(
    dead_code,
    reason = "This suite does not inspect the recorded requests."
)]
#[path = "fixtures/sse_server.rs"]
mod sse_server;

use futures::StreamExt as _;
use secrecy::SecretString;
use serde_json::{Value, json};
use sse_server::{SseServer, event};
use std::{error::Error, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use tqa_llm::{Auth, HttpConfig, LlmError, Registry, RetryPolicy, StreamLimits, provider_for};
use tqa_testkit::{FakeClock, FakeModelServer, FakeSleeper, FixedJitter, Script, Scripted};
use tqa_types::GATEWAY_ERROR_HEADER;

/// The route's own key: no known credential form, so only the exact replacement can take it out.
const KEY: &str = "demo-secret";
const BODY: &str = r#"{"error":{"message":"Rate limit reached for organization acme-lab on key demo-secret, Bearer tok9. Try again in 20s.","type":"requests"}}"#;
const WORDS: &str = "Rate limit reached for organization acme-lab on key [redacted], Bearer [redacted] Try again in 20s.";

/// One answer of the model server: status, Retry-After, one more header, body.
type Answer<'a> = (u16, Option<&'a str>, Option<(&'a str, &'a str)>, &'a str);

/// What the provider reports for each answer.
async fn errors(answers: &[Answer<'_>]) -> Result<Vec<LlmError>, Box<dyn Error>> {
    let scripts = answers
        .iter()
        .map(|(code, retry_after, header, body)| {
            let mut events = vec![Scripted::Status {
                code: *code,
                body: (*body).into(),
                retry_after: retry_after.map(str::to_owned),
            }];
            if let Some((name, value)) = header {
                events.push(Scripted::Header((*name).into(), (*value).into()));
            }
            Script::new(events)
        })
        .collect();
    let clock = FakeClock::new();
    let server = FakeModelServer::start(scripts, Arc::new(FakeSleeper::new(clock.clone()))).await?;
    let mut route = fixtures::route(server.base_url())?;
    route.auth = Auth::Bearer;
    route.key_ref = Some("secrets/test".into());
    let provider = provider_for(
        route,
        Some(SecretString::from(KEY)),
        HttpConfig::new(StreamLimits::RECOMMENDED),
        Arc::new(clock.clone()),
        Arc::new(FakeSleeper::new(clock.clone())),
    )?;
    let mut errors = Vec::new();
    for _ in answers {
        errors.push(
            provider
                .complete(fixtures::request(), CancellationToken::new())
                .await
                .err()
                .ok_or("accepted HTTP error")?,
        );
    }
    server.shutdown().await?;
    Ok(errors)
}

#[tokio::test]
async fn llm_u_062_a_limit_keeps_the_providers_words_cleaned_as_any_failures()
-> Result<(), Box<dyn Error>> {
    let errors = errors(&[
        (400, None, None, BODY),
        (429, None, None, BODY),
        (429, Some("20"), None, BODY),
        (503, Some("20"), None, BODY),
    ])
    .await?;
    for error in &errors {
        // The 400 is the measure: one way for every kind. An account's name isn't a credential and stays, as there.
        assert_eq!(error.provider_message().as_deref(), Some(WORDS));
        for text in [error.to_string(), format!("{error:?}")] {
            assert!(!text.contains(KEY), "{text}");
        }
    }
    // The error's own text is logged: a limit's never holds the provider's words.
    for error in &errors[1..] {
        for text in [error.to_string(), format!("{error:?}")] {
            assert!(
                !text.contains("acme-lab") && !text.contains("tok9"),
                "{text}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn llm_u_062_the_words_change_nothing_but_the_words() -> Result<(), Box<dyn Error>> {
    let policy = RetryPolicy::new(3, Duration::from_secs(2), Duration::from_secs(30), true)?;
    for (status, retry_after) in [
        (429, None),
        (429, Some("20")),
        (429, Some("90")),
        (503, Some("20")),
    ] {
        let errors = errors(&[
            (status, retry_after, None, BODY),
            (status, retry_after, None, ""),
        ])
        .await?;
        let [with, without] = errors.as_slice() else {
            return Err("two answers expected".into());
        };
        assert_eq!(with.provider_message().as_deref(), Some(WORDS));
        assert_eq!(
            without.provider_message(),
            None,
            "an empty body says nothing"
        );
        assert_eq!(with.to_string(), without.to_string());
        assert_eq!(
            (with.code(), with.retryable()),
            (without.code(), without.retryable())
        );
        for attempt in 1..=3 {
            assert_eq!(
                policy.next_delay(attempt, with, &mut FixedJitter::new(0.5)?)?,
                policy.next_delay(attempt, without, &mut FixedJitter::new(0.5)?)?,
                "{status} {retry_after:?}, attempt {attempt}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn llm_u_062_the_gateways_own_answers_never_read_as_the_providers()
-> Result<(), Box<dyn Error>> {
    let throttle = Some((tqa_llm::RELAY_THROTTLE_HEADER, "user"));
    let refusal = Some((GATEWAY_ERROR_HEADER, "store_unavailable"));
    let errors = errors(&[
        (429, Some("3"), throttle, BODY),
        (429, Some("3"), refusal, BODY),
        (503, Some("3"), refusal, BODY),
    ])
    .await?;
    assert!(matches!(errors[0], LlmError::Throttled { .. }));
    assert!(matches!(
        errors[1],
        LlmError::GatewayRefused { status: 429, .. }
    ));
    assert!(matches!(
        errors[2],
        LlmError::GatewayRefused { status: 503, .. }
    ));
    for error in &errors {
        assert_eq!(error.provider_message(), None, "{error:?}");
    }
    Ok(())
}

/// The error that ends a stream of `protocol` whose one event is `data`, on a route with a key of its own.
async fn in_stream(protocol: &str, data: &Value) -> Result<LlmError, Box<dyn Error>> {
    let server = SseServer::start(vec![vec![event(data)]]).await?;
    let base = &server.base_url;
    let registry = Registry::from_toml(&format!(
        "[[routes]]\nname='test'\nprotocol='{protocol}'\nbase_url='{base}'\nmodel='fake-model'\nauth={{kind='bearer'}}\nkey_ref='secrets/test'\nmax_output=1024\n"
    ))?;
    let clock = FakeClock::new();
    let provider = provider_for(
        registry.get("test").ok_or("missing route")?.clone(),
        Some(SecretString::from(KEY)),
        HttpConfig::new(StreamLimits::RECOMMENDED),
        Arc::new(clock.clone()),
        Arc::new(FakeSleeper::new(clock)),
    )?;
    let mut stream = provider
        .complete(fixtures::request(), CancellationToken::new())
        .await?;
    while let Some(item) = stream.next().await {
        if let Err(error) = item {
            return Ok(error);
        }
    }
    Err("the stream's error was ignored".into())
}

/// `[protocol, what the server says, the run's code]`: every way a limit, an overload or a failure of the server stands inside a stream.
fn limits(message: &Value) -> [(&'static str, Value, &'static str); 11] {
    let coded = |code: &str| json!({"code":code,"message":message});
    let typed = |kind: &str| json!({"type":"error","error":{"type":kind,"message":message}});
    let responses = "openai_responses";
    [
        (
            responses,
            json!({"type":"error","code":"rate_limit_exceeded","message":message,"param":null}),
            "rate_limited",
        ),
        (
            responses,
            json!({"type":"response.failed","response":{"status":"failed","error":coded("rate_limit_exceeded")}}),
            "rate_limited",
        ),
        (
            responses,
            json!({"type":"response.failed","response":{"status":"failed","error":coded("server_is_overloaded")}}),
            "unavailable",
        ),
        ("openai_chat", json!({"error":coded("429")}), "rate_limited"),
        ("openai_chat", json!({"error":coded("529")}), "unavailable"),
        (
            "anthropic_messages",
            typed("rate_limit_error"),
            "rate_limited",
        ),
        (
            "anthropic_messages",
            typed("overloaded_error"),
            "unavailable",
        ),
        (
            responses,
            json!({"type":"response.failed","response":{"status":"failed","error":coded("server_error")}}),
            "unavailable",
        ),
        ("openai_chat", json!({"error":coded("502")}), "unavailable"),
        (
            "openai_chat",
            json!({"error":{"type":"internal_error","message":message}}),
            "unavailable",
        ),
        ("anthropic_messages", typed("api_error"), "unavailable"),
    ]
}

#[tokio::test]
async fn llm_u_062_a_limit_inside_the_stream_keeps_the_providers_words()
-> Result<(), Box<dyn Error>> {
    let said = serde_json::from_str::<Value>(BODY)?["error"]["message"].clone();
    for ((protocol, with, code), (_, without, _)) in
        limits(&said).into_iter().zip(limits(&Value::Null))
    {
        let error = in_stream(protocol, &with).await?;
        let silent = in_stream(protocol, &without).await?;
        assert_eq!(error.provider_message().as_deref(), Some(WORDS), "{with}");
        assert_eq!(silent.provider_message(), None, "{without}");
        assert_eq!((error.code(), error.retryable()), (code, true), "{with}");
        assert_eq!(
            (silent.code(), silent.retryable()),
            (code, true),
            "{without}"
        );
        // Neither names a wait, and the logged text never holds the words.
        for error in [&error, &silent] {
            assert!(matches!(
                error,
                LlmError::RateLimited {
                    retry_after: None,
                    ..
                } | LlmError::Unavailable {
                    retry_after: None,
                    ..
                } | LlmError::ServerFailed { .. }
            ));
        }
        assert_eq!(format!("{error} {error:?}"), format!("{silent} {silent:?}"));
    }
    Ok(())
}

/// A refusal inside a stream loses the route's key as well, also where the bound cut the words inside the key.
#[tokio::test]
async fn llm_u_062_no_words_of_a_stream_hold_the_routes_own_key() -> Result<(), Box<dyn Error>> {
    let before = "word ".repeat(58);
    for (message, expected) in [
        (
            format!("The key {KEY} was refused"),
            "The key [redacted] was refused".to_owned(),
        ),
        // 290 characters, then the key's first 9 before the bound of 300.
        (
            format!("{before}{KEY} was refused"),
            format!("{}…", before.trim_end()),
        ),
    ] {
        let refusal =
            json!({"type":"error","code":"invalid_prompt","message":message,"param":null});
        let words = in_stream("openai_responses", &refusal)
            .await?
            .provider_message()
            .unwrap_or_default();
        assert!(!words.contains("demo"), "{words}");
        assert_eq!(words.replace(" …", "…"), expected);
        assert!(tqa_types::valid_provider_message(&words));
    }
    Ok(())
}
