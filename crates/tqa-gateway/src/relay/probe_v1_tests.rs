//! An address without its version path (GW-U-359 to GW-U-361): the check looks once at `<address>/v1` and says whether the
//! protocol's endpoint is there. The statuses and kinds of the first table's answers are a real server's, seen on 31 Dec 2026;
//! the words in them are made up.
use super::{
    RelayConfig,
    probe::{Failure, Observation, Probe, run},
    probe_tests::{NONCE, TestResult, limiter, probe, route},
};
use axum::{
    body::Bytes,
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse as _, Response},
};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use tqa_llm::Route;

/// What the server answers at one path: its status, content type and body.
type Answer = (u16, &'static str, &'static str);
const JSON: &str = "application/json";
const HTML: &str = "text/html";
const NGINX_405: Answer = (
    405,
    HTML,
    "<html>\r\n<head><title>405 Not Allowed</title></head>\r\n<body>\r\n<center><h1>405 Not Allowed</h1></center>\r\n\
     <hr><center>nginx</center>\r\n</body>\r\n</html>\r\n",
);
const NO_SUCH_ENDPOINT: Answer = (
    404,
    JSON,
    r#"{"error":{"code":"unsupported_endpoint","message":"Unsupported endpoint","type":"invalid_request_error"}}"#,
);
/// The protocols, the paths they add, and what the real server said there under `/v1`.
const PROTOCOLS: [(&str, &str, Answer); 3] = [
    (
        "anthropic_messages",
        "/messages",
        (
            502,
            JSON,
            r#"{"type":"error","error":{"type":"api_error","message":"Service temporarily unavailable"}}"#,
        ),
    ),
    (
        "openai_responses",
        "/responses",
        (
            400,
            JSON,
            r#"{"error":{"message":"model is required","type":"invalid_request_error"}}"#,
        ),
    ),
    (
        "openai_chat",
        "/chat/completions",
        (
            400,
            JSON,
            r#"{"error":{"message":"model is required","type":"invalid_request_error"}}"#,
        ),
    ),
];

/// One request as the server got it: its path, its body and its key.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Got {
    path: String,
    body: String,
    key: Option<String>,
}
/// A server that answers `first` at a protocol's own path and `v1` at the same path under `/v1`, the latter after `wait`.
struct Server {
    address: String,
    got: Arc<Mutex<Vec<Got>>>,
    serving: tokio::task::JoinHandle<()>,
}
impl Server {
    async fn start(first: Answer, v1: Answer, wait: Duration) -> std::io::Result<Self> {
        let got: Arc<Mutex<Vec<Got>>> = Arc::default();
        let seen = got.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = format!("http://{}", listener.local_addr()?);
        let app = axum::Router::new().fallback(move |uri: Uri, headers: HeaderMap, body: Bytes| {
            let seen = seen.clone();
            async move { answer(&seen, (first, v1, wait), &uri, &headers, &body).await }
        });
        let serving = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self {
            address,
            got,
            serving,
        })
    }
    fn got(&self) -> Vec<Got> {
        self.got
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.serving.abort();
    }
}
async fn answer(
    seen: &Mutex<Vec<Got>>,
    (first, v1, wait): (Answer, Answer, Duration),
    uri: &Uri,
    headers: &HeaderMap,
    body: &Bytes,
) -> Response {
    seen.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Got {
            path: uri.path().to_owned(),
            body: String::from_utf8_lossy(body).into_owned(),
            key: headers
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        });
    let known = |path: &str| PROTOCOLS.iter().any(|(_, own, _)| *own == path);
    let (status, kind, text) = match uri.path().strip_prefix("/v1") {
        Some(path) if known(path) => {
            tokio::time::sleep(wait).await;
            v1
        }
        Some(_) => NO_SUCH_ENDPOINT,
        None => first,
    };
    let mut response = (
        StatusCode::from_u16(status).unwrap_or(StatusCode::IM_A_TEAPOT),
        [(header::CONTENT_TYPE, kind)],
        text,
    )
        .into_response();
    if (300..400).contains(&status) {
        response.headers_mut().insert(
            header::LOCATION,
            header::HeaderValue::from_static("/v1/elsewhere"),
        );
    }
    response
}

fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
}
fn keyless<'a>(client: &'a reqwest::Client, config: &'a RelayConfig, route: &Route) -> Probe<'a> {
    Probe {
        client,
        config,
        limiter: limiter(route),
        secret: None,
        nonce: NONCE.into(),
    }
}
fn failure(observed: &Observation) -> Result<&Failure, Box<dyn std::error::Error>> {
    Ok(observed.failure.as_ref().ok_or("the check passed")?)
}

// TEST: GW-U-359
/// The three protocols on that server, whose own paths nginx refused with 405: each check finds its endpoint under `/v1`, with
/// one request more, which carries the key and asks no model anything. What the check says of the first request stays.
#[tokio::test]
async fn gw_u_359_an_address_without_its_version_path_is_looked_at_once_under_v1() -> TestResult {
    for (protocol, path, v1) in PROTOCOLS {
        for end in ["", "/"] {
            let server = Server::start(NGINX_405, v1, Duration::ZERO).await?;
            let mut route = route(protocol, &format!("{}{end}", server.address), "")?;
            route.auth = tqa_llm::Auth::Bearer;
            route.key_ref = Some("secrets/probed".into());
            let (client, config) = (client()?, RelayConfig::default());
            let asked = Probe {
                secret: Some("made-up-key".to_owned().into()),
                ..keyless(&client, &config, &route)
            };
            let observed = run(&route, asked, &CancellationToken::new()).await;
            let failure = failure(&observed)?;
            assert_eq!(
                (failure.code, failure.status, failure.at_v1),
                ("endpoint_missing", Some(405), Some(true)),
                "{protocol} {end:?}"
            );
            assert!(
                failure
                    .excerpt
                    .as_deref()
                    .is_some_and(|words| words.contains("nginx")),
                "the first answer's words: {failure:?}"
            );
            let got = server.got();
            assert_eq!(
                got.iter().map(|one| one.path.clone()).collect::<Vec<_>>(),
                [path.to_owned(), format!("/v1{path}")],
                "{protocol} {end:?}"
            );
            assert_eq!(got[1].body, "{}", "{protocol}: no model is asked");
            assert_eq!(
                got[1].key.as_deref(),
                Some("Bearer made-up-key"),
                "{protocol}"
            );
        }
    }
    Ok(())
}

// TEST: GW-U-360
/// What says that an endpoint is there, and what doesn't. A server's own failure counts: without `/v1` the same server has just said
/// that there is nothing.
#[tokio::test]
async fn gw_u_360_which_answers_under_v1_say_that_an_endpoint_is_there() -> TestResult {
    let there: [Answer; 10] = [
        (400, JSON, r#"{"error":"model is required"}"#),
        (401, JSON, r#"{"error":"no key"}"#),
        (403, JSON, r#"{"error":"not for this key"}"#),
        (404, JSON, r#"{"error":{"message":"model '' not found"}}"#),
        (422, JSON, r#"{"detail":"field required: model"}"#),
        (429, JSON, r#"{"error":"slow down"}"#),
        (500, "text/plain", "Internal Server Error"),
        (502, JSON, r#"{"error":"Service temporarily unavailable"}"#),
        (
            200,
            "application/json; charset=utf-8",
            r#"{"error":"model is required"}"#,
        ),
        (200, "text/event-stream", "event: error\ndata: {}\n\n"),
    ];
    let not_there: [Answer; 6] = [
        NO_SUCH_ENDPOINT,
        (404, "text/plain", "404 page not found"),
        NGINX_405,
        (302, HTML, "moved"),
        (200, HTML, "<!doctype html><title>Sign in</title>"),
        (418, JSON, "{}"),
    ];
    for (answers, expected) in [(&there[..], Some(true)), (&not_there[..], None)] {
        for &v1 in answers {
            let server = Server::start(NO_SUCH_ENDPOINT, v1, Duration::ZERO).await?;
            let route = route("openai_chat", &server.address, "")?;
            let observed = probe(&route, limiter(&route)).await?;
            let failure = failure(&observed)?;
            assert_eq!(
                (failure.code, failure.status, failure.at_v1),
                ("endpoint_missing", Some(404), expected),
                "{v1:?}"
            );
            assert_eq!(
                server.got().len(),
                2,
                "{v1:?}: asked once, and no redirect followed"
            );
        }
    }
    Ok(())
}

// TEST: GW-U-360
/// A look that takes too long says nothing.
#[tokio::test]
async fn gw_u_360_a_look_that_takes_too_long_says_nothing() -> TestResult {
    let (_, _, v1) = PROTOCOLS[2];
    let server = Server::start(NGINX_405, v1, Duration::from_mins(2)).await?;
    let route = route("openai_chat", &server.address, "")?;
    let (client, config) = (client()?, RelayConfig::default());
    let asked = keyless(&client, &config, &route);
    let begun = std::time::Instant::now();
    let found = super::probe_v1::endpoint_there(&route, &asked, Duration::from_millis(300)).await;
    assert!(!found);
    assert!(
        begun.elapsed() < Duration::from_secs(20),
        "it waits as long as it is told"
    );
    assert_eq!(server.got().len(), 1, "it was asked");
    Ok(())
}

// TEST: GW-U-360
/// Stop ends the check while it looks.
#[tokio::test]
async fn gw_u_360_stop_ends_the_look() -> TestResult {
    let (_, _, v1) = PROTOCOLS[2];
    let server = Server::start(NGINX_405, v1, Duration::from_mins(2)).await?;
    let route = route("openai_chat", &server.address, "")?;
    let (client, config, stop) = (client()?, RelayConfig::default(), CancellationToken::new());
    let looking = async {
        while server.got().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        stop.cancel();
    };
    let checked = run(&route, keyless(&client, &config, &route), &stop);
    let both = async { tokio::join!(checked, looking).0 };
    let observed = tokio::time::timeout(Duration::from_secs(8), both).await?;
    assert_eq!(failure(&observed)?.code, "cancelled");
    Ok(())
}

// TEST: GW-U-361
/// No second look where the address has a path, or where the first answer says something else.
#[tokio::test]
async fn gw_u_361_nothing_else_is_looked_at_twice() -> TestResult {
    let there = (400, JSON, r#"{"error":"model is required"}"#);
    for (path, first, code) in [
        ("/api", NGINX_405, "endpoint_missing"),
        ("/api/", NO_SUCH_ENDPOINT, "endpoint_missing"),
        ("", (401, JSON, "{}"), "auth_rejected"),
        (
            "",
            (404, JSON, r#"{"error":"model m not found"}"#),
            "not_found",
        ),
        ("", (500, JSON, "{}"), "upstream_error"),
        ("", (200, HTML, "<!doctype html>"), "not_streaming"),
    ] {
        let server = Server::start(first, there, Duration::ZERO).await?;
        let route = route("openai_chat", &format!("{}{path}", server.address), "")?;
        let observed = probe(&route, limiter(&route)).await?;
        let failure = failure(&observed)?;
        assert_eq!(
            (failure.code, failure.at_v1),
            (code, None),
            "{path} {first:?}"
        );
        assert_eq!(server.got().len(), 1, "{path} {first:?}");
    }
    // The path is there already, and the endpoint isn't.
    let server = Server::start(NGINX_405, NO_SUCH_ENDPOINT, Duration::ZERO).await?;
    let route = route("openai_chat", &format!("{}/v1", server.address), "")?;
    let observed = probe(&route, limiter(&route)).await?;
    assert_eq!(failure(&observed)?.at_v1, None);
    assert_eq!(server.got().len(), 1);
    Ok(())
}
