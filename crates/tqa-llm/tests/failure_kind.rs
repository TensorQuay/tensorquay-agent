//! LLM-U-064: what kind of failure a provider's error is for the person (ADR-0048, section 14): the content was refused,
//! somebody has to act first, or it may pass by itself.
use std::time::Duration;
use tqa_llm::LlmError;
use tqa_types::RunFailure::{self, ActionNeeded, Passing, Refused};

fn http(status: u16) -> LlmError {
    LlmError::Http {
        status,
        body_excerpt: String::new(),
    }
}
fn gateway(code: &str, status: u16) -> LlmError {
    LlmError::GatewayRefused {
        code: code.into(),
        status,
        retry_after: None,
    }
}

// TEST: LLM-U-064
#[test]
fn llm_u_064_an_http_status_says_what_kind_of_failure_it_is() {
    for (status, kind) in [
        (400, Refused),
        (413, Refused),
        (422, Refused),
        (451, Refused),
        (401, ActionNeeded),
        (402, ActionNeeded),
        (403, ActionNeeded),
        (404, ActionNeeded),
        (408, Passing),
        (429, Passing),
        (500, Passing),
        (503, Passing),
        (529, Passing),
    ] {
        assert_eq!(http(status).failure(), kind, "{status}");
    }
    for error in [
        LlmError::RateLimited {
            retry_after: None,
            message: None,
            code: None,
        },
        LlmError::Unavailable {
            message: None,
            retry_after: Some(Duration::from_secs(1)),
        },
        LlmError::ServerFailed { message: None },
        LlmError::Malformed("half an answer".into()),
        LlmError::Io("cut".into()),
    ] {
        assert_eq!(error.failure(), Passing, "{error}");
    }
}

// TEST: LLM-U-064
/// The gateway's own refusal is never the provider's word on the content.
#[test]
fn llm_u_064_the_gateways_own_refusal_passes_or_needs_somebody() {
    assert_eq!(gateway("restarting", 503).failure(), Passing);
    assert_eq!(gateway("route_disabled", 403).failure(), ActionNeeded);
    assert_eq!(gateway("invalid_request", 400).failure(), ActionNeeded);
}

// TEST: LLM-U-064
/// Inside the stream there is no status, only the server's own word: one about the account, or the content.
#[test]
fn llm_u_064_a_refusal_inside_the_stream_is_read_by_its_code() {
    let kinds: [(&str, RunFailure); 13] = [
        ("content_policy_violation", Refused),
        ("content_filter", Refused),
        ("invalid_prompt", Refused),
        ("invalid_request_error", Refused),
        ("context_length_exceeded", Refused),
        ("invalid_api_key", ActionNeeded),
        ("authentication_error", ActionNeeded),
        ("permission_error", ActionNeeded),
        ("insufficient_quota", ActionNeeded),
        ("billing_hard_limit_reached", ActionNeeded),
        ("model_not_found", ActionNeeded),
        ("not_found_error", ActionNeeded),
        ("403", ActionNeeded),
    ];
    for (code, kind) in kinds {
        let error = LlmError::Model {
            code: code.into(),
            message: None,
        };
        assert_eq!(error.failure(), kind, "{code}");
    }
}

// TEST: LLM-U-067
/// Only what is known as a refusal of the content is one: a watcher's reports wait for a person after it. When in doubt the task
/// goes on (decided on 29 Dec 2026).
#[test]
fn llm_u_067_what_isnt_known_as_a_refusal_may_pass() {
    for code in [
        "unknown",
        "timeout_error",
        "408",
        "api_error",
        "engine_dead",
        "418",
    ] {
        let error = LlmError::Model {
            code: code.into(),
            message: None,
        };
        assert_eq!(error.failure(), Passing, "{code}");
    }
    for code in [
        "400",
        "413",
        "422",
        "request_too_large",
        "context_window_exceeded",
    ] {
        let error = LlmError::Model {
            code: code.into(),
            message: None,
        };
        assert_eq!(error.failure(), Refused, "{code}");
    }
    for (status, kind) in [
        (405, Passing),
        (409, Passing),
        (418, Passing),
        (415, Refused),
    ] {
        assert_eq!(http(status).failure(), kind, "{status}");
    }
}
