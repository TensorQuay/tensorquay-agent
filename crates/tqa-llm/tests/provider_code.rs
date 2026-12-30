//! LLM-U-065: the provider's own error code, for `run.failed` and `provider.retry`. It comes from the error object's `code`,
//! else from its `type`, and only in a form that a key hardly ever has: lower-case letters and underscores, at most 48, or
//! a number of at most six digits. A provider that repeats the key it was sent, also in the code's place, gives nothing
//! away: the key is taken out before the code is read. An account without credit needs somebody, whatever the status.
#[allow(
    dead_code,
    reason = "This suite uses only some of the shared provider fixtures."
)]
#[path = "fixtures/http.rs"]
mod fixtures;

use secrecy::SecretString;
use std::{error::Error, sync::Arc};
use tokio_util::sync::CancellationToken;
use tqa_llm::{Auth, HttpConfig, LlmError, StreamLimits, provider_for};
use tqa_testkit::{FakeClock, FakeModelServer, FakeSleeper, Script, Scripted};
use tqa_types::RunFailure::{ActionNeeded, Passing, Refused};

type TestResult = Result<(), Box<dyn Error>>;

/// Two made-up keys: one of a known form, and one that is a plain word like any code.
const PREFIXED: &str = "sk-proj-plum47garden";
const PLAIN: &str = "plumtreegardenhouse";

fn code(body: &str) -> Option<String> {
    LlmError::Http {
        status: 400,
        body_excerpt: body.into(),
    }
    .provider_code()
}

// TEST: LLM-U-065
#[test]
fn llm_u_065_the_code_is_read_from_the_error_object() {
    for (body, expected) in [
        (
            r#"{"error":{"message":"m","type":"invalid_request_error","code":"context_length_exceeded"}}"#,
            Some("context_length_exceeded"),
        ),
        (
            r#"{"error":{"message":"m","type":"insufficient_quota","code":null}}"#,
            Some("insufficient_quota"),
        ),
        (
            r#"{"type":"error","error":{"type":"overloaded_error","message":"m"}}"#,
            Some("overloaded_error"),
        ),
        (r#"[{"error":{"code":400,"message":"m"}}]"#, Some("400")),
        (r#"{"error":{"code":"1113","message":"m"}}"#, Some("1113")),
        (
            r#"{"code":"invalid_api_key","message":"m"}"#,
            Some("invalid_api_key"),
        ),
        // The envelope's own type says only that it is an error.
        (r#"{"type":"error","message":"m"}"#, None),
        (r#"{"error":"insufficient_quota"}"#, None),
        ("insufficient_quota", None),
        ("", None),
    ] {
        assert_eq!(code(body).as_deref(), expected, "{body}");
    }
}

// TEST: LLM-U-065
#[test]
fn llm_u_065_a_code_of_another_form_is_left_out_and_the_type_counts() {
    for wrong in [
        r#""Arrearage""#,
        r#""rate limit""#,
        r#""rate-limit""#,
        r#""[redacted]""#,
        r#""""#,
        "1234567",
        "-1",
        "4.5",
        "true",
        r#"{"a":1}"#,
    ] {
        let alone = format!(r#"{{"error":{{"code":{wrong},"message":"m"}}}}"#);
        assert_eq!(code(&alone), None, "{wrong}");
        let typed = format!(r#"{{"error":{{"code":{wrong},"type":"rate_limit_error"}}}}"#);
        assert_eq!(code(&typed).as_deref(), Some("rate_limit_error"), "{wrong}");
    }
    let bare = format!(r#"{{"error":{{"code":"{}"}}}}"#, "a".repeat(49));
    assert_eq!(code(&bare), None);
    // Shaped like a key: what the words lose (LLM-U-036), the code loses too.
    for key in [PREFIXED, "0123456789abcdef0123456789abcdef0123"] {
        assert_eq!(
            code(&format!(r#"{{"error":{{"code":"{key}"}}}}"#)),
            None,
            "{key}"
        );
    }
}

// TEST: LLM-U-065
/// Inside the stream the code is known already; only its form counts here. Other errors have none.
#[test]
fn llm_u_065_inside_the_stream_and_where_there_is_none() {
    let refused = |code: &str| LlmError::Model {
        code: code.into(),
        message: None,
    };
    assert_eq!(
        refused("content_policy_violation")
            .provider_code()
            .as_deref(),
        Some("content_policy_violation")
    );
    // `unknown` is our own word for a server that named nothing.
    for ours in ["unknown", PREFIXED, "Arrearage"] {
        assert_eq!(refused(ours).provider_code(), None, "{ours}");
    }
    for error in [
        LlmError::Io("cut".into()),
        LlmError::ServerFailed { message: None },
        LlmError::GatewayRefused {
            code: "secret_unavailable".into(),
            status: 503,
            retry_after: None,
        },
    ] {
        assert_eq!(error.provider_code(), None, "{error}");
    }
}

/// What a real server's answers become for a route that sends `key`.
async fn answered(key: &str, answers: &[(u16, String)]) -> Result<Vec<LlmError>, Box<dyn Error>> {
    let scripts = answers
        .iter()
        .map(|(status, body)| {
            Script::new(vec![Scripted::Status {
                code: *status,
                body: body.clone(),
                retry_after: None,
            }])
        })
        .collect();
    let clock = FakeClock::new();
    let server = FakeModelServer::start(scripts, Arc::new(FakeSleeper::new(clock.clone()))).await?;
    let mut route = fixtures::route(server.base_url())?;
    route.auth = Auth::Bearer;
    route.key_ref = Some("secrets/test".into());
    let provider = provider_for(
        route,
        Some(SecretString::from(key)),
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

// TEST: LLM-U-065
#[tokio::test]
async fn llm_u_065_a_key_in_the_codes_place_never_passes() -> TestResult {
    for key in [PREFIXED, PLAIN] {
        let answers: Vec<(u16, String)> = [400, 401, 429, 500]
            .into_iter()
            .flat_map(|status| {
                [
                    format!(r#"{{"error":{{"code":"{key}","message":"no such key {key}"}}}}"#),
                    format!(r#"{{"error":{{"type":"{key}","message":"no such key {key}"}}}}"#),
                ]
                .map(|body| (status, body))
            })
            .collect();
        for error in answered(key, &answers).await? {
            assert_eq!(error.provider_code(), None, "{error}");
            let words = error.provider_message().unwrap_or_default();
            assert!(!words.contains(key), "{words}");
            assert!(!format!("{error} {error:?}").contains(key), "{error}");
        }
    }
    Ok(())
}

// TEST: LLM-U-065
/// A limit says which one: its code and words were lost. How it is asked again stays.
#[tokio::test]
async fn llm_u_065_a_429_keeps_its_code_and_words() -> TestResult {
    let answers = [
        r#"{"error":{"code":"insufficient_quota","message":"You exceeded your current quota"}}"#,
        r#"{"error":{"code":"rate_limit_exceeded","message":"Limit 3 per minute"}}"#,
        "slow down",
    ]
    .map(|body| (429, body.to_owned()));
    let errors = answered(PREFIXED, &answers).await?;
    let expected = [
        (
            Some("insufficient_quota"),
            "You exceeded your current quota",
            ActionNeeded,
        ),
        (Some("rate_limit_exceeded"), "Limit 3 per minute", Passing),
        (None, "slow down", Passing),
    ];
    for (error, (code, words, failure)) in errors.iter().zip(expected) {
        assert!(matches!(error, LlmError::RateLimited { .. }), "{error:?}");
        assert!(error.retryable());
        assert_eq!(error.code(), "rate_limited");
        assert_eq!(error.provider_code().as_deref(), code);
        assert_eq!(error.provider_message().as_deref(), Some(words));
        assert_eq!(error.failure(), failure, "{words}");
    }
    Ok(())
}

// TEST: LLM-U-065
/// The limit ADR-0048 named: some providers answer an empty account with 400. Their code says so, their words never count.
#[test]
fn llm_u_065_an_account_without_credit_needs_somebody_also_with_400() {
    let kind = |status, body: &str| {
        LlmError::Http {
            status,
            body_excerpt: body.into(),
        }
        .failure()
    };
    for code in [
        "insufficient_quota",
        "billing_hard_limit_reached",
        "credit_balance_too_low",
        "invalid_api_key",
    ] {
        let body = format!(r#"{{"error":{{"code":"{code}","message":"m"}}}}"#);
        assert_eq!(kind(400, &body), ActionNeeded, "{code}");
    }
    for body in [
        r#"{"error":{"code":"context_length_exceeded","message":"m"}}"#,
        r#"{"error":{"code":"content_policy_violation","message":"m"}}"#,
        r#"{"error":{"type":"invalid_request_error","message":"your credit balance is too low"}}"#,
        "",
    ] {
        assert_eq!(kind(400, body), Refused, "{body}");
    }
    assert_eq!(
        kind(500, r#"{"error":{"code":"insufficient_quota"}}"#),
        Passing
    );
}
