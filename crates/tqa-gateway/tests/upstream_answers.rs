//! GW-I-609 and GW-I-610: what an upstream answers never carries the credential the gateway sent with the request, in any
//! of its spellings: not from the relay (three protocols, each way of sending a key, errors, streams, headers and the
//! model list), not from a connector, a decision engine or a short title. Status, waits, usage and the other words stay.
#[path = "support/fixture.rs"]
mod support;

use axum::{
    Router,
    body::{Body, Bytes},
    extract::Request,
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{net::SocketAddr, time::Duration};
use support::{Fixture, TestResult};
use tqa_types::{ConversationId, Event, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A made-up key of no known form, with the characters that regular expressions, JSON and URLs treat specially.
const KEY: &str = "plum-tree/47+garden=\"x";
/// Between 8 and 15 characters: taken out of errors, left in normal answers.
const WORD: &str = "lm-studio-x";
/// Below 8 characters: an ordinary word.
const SHORT: &str = "ollama";

/// `key` as an upstream may write it inside a JSON string.
fn spellings(key: &str) -> Vec<String> {
    let json = json!(key).to_string();
    let json = json[1..json.len() - 1].to_owned();
    let every = |write: fn(u8) -> String| key.bytes().map(write).collect::<String>();
    vec![
        json.replace('/', "\\/"),
        json,
        every(|byte| format!("\\u{byte:04x}")),
        every(|byte| format!("\\u{byte:04X}")),
        every(|byte| format!("%{byte:02X}")),
        url::form_urlencoded::byte_serialize(key.as_bytes()).collect(),
        STANDARD.encode(key),
        URL_SAFE_NO_PAD.encode(key),
        STANDARD.encode(format!("Bearer {key}")),
        STANDARD.encode(format!("user:{key}")),
    ]
}

fn words(key: &str) -> String {
    format!(
        "The key was refused: {} . Ask your provider.",
        spellings(key).join(" , ")
    )
}

/// No spelling of `key` in `text`, and the words around it are all there.
fn clean(text: &str, key: &str, case: &str) -> TestResult {
    for spelling in spellings(key) {
        if text.contains(&spelling) {
            return Err(format!("{case}: {spelling} is in {text}").into());
        }
    }
    // The part of a longer base64 blob that only the key decides.
    let blob = STANDARD.encode(format!("Bearer {key}"));
    if key.len() >= 16 && text.contains(&blob[12..blob.len() - 4]) {
        return Err(format!("{case}: a blob holds the key: {text}").into());
    }
    for kept in ["The key was refused", "Ask your provider."] {
        if !text.contains(kept) {
            return Err(format!("{case}: {kept:?} is missing in {text}").into());
        }
    }
    Ok(())
}

/// The credential as it arrived: bearer, a header of its own, or in the address.
fn arrived(headers: &HeaderMap, uri: &Uri) -> String {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let query = uri.query().unwrap_or_default().as_bytes();
    header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .or_else(|| header("x-api-key"))
        .map(str::to_owned)
        .or_else(|| {
            url::form_urlencoded::parse(query)
                .find(|(name, _)| name == "key")
                .map(|(_, value)| value.into_owned())
        })
        .unwrap_or_else(|| "no key".to_owned())
}

fn failed(status: StatusCode, key: &str) -> Response {
    let body = format!(
        "{{\"error\":{{\"message\":\"{}\",\"type\":\"invalid_request_error\"}}}}",
        words(key)
    );
    let cache = format!("private, x={}", URL_SAFE_NO_PAD.encode(key));
    let headers = [
        ("content-type", "application/json"),
        ("retry-after", "7"),
        ("cache-control", cache.as_str()),
    ];
    (status, headers, body).into_response()
}

/// An event stream sent in pieces that cut each event in the middle.
fn events(events: &[String]) -> Response {
    let mut pieces = Vec::new();
    for event in events {
        let event = format!("data: {event}\n\n");
        let (first, second) = event.split_at(event.len() / 2);
        pieces.extend([first.to_owned(), second.to_owned()]);
    }
    let stream = futures::stream::unfold(pieces.into_iter(), async |mut pieces| {
        let piece = pieces.next()?;
        tokio::time::sleep(Duration::from_millis(3)).await;
        Some((Ok::<_, std::io::Error>(piece), pieces))
    });
    (
        [("content-type", "text/event-stream")],
        Body::from_stream(stream),
    )
        .into_response()
}

/// The scripted upstream: the last `case-…` in the request says how it answers; it repeats the credential it got.
async fn upstream(request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let key = arrived(&parts.headers, &parts.uri);
    let body = axum::body::to_bytes(body, 1 << 20)
        .await
        .unwrap_or_else(|_| Bytes::new());
    let text = String::from_utf8_lossy(&body);
    let case = text
        .rsplit("case-")
        .next()
        .filter(|_| text.contains("case-"));
    let case: String = case
        .unwrap_or("none")
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    let said = words(&key);
    if parts.uri.path().ends_with("/models") {
        return axum::Json(json!({"data": [{"id": "m", "owned_by": key, "note": "The key was refused. Ask your provider."}]}))
            .into_response();
    }
    match case.as_str() {
        "400" => failed(StatusCode::BAD_REQUEST, &key),
        "401" => failed(StatusCode::UNAUTHORIZED, &key),
        "403" => failed(StatusCode::FORBIDDEN, &key),
        "429" => failed(StatusCode::TOO_MANY_REQUESTS, &key),
        "encoding" => {
            let asked = parts
                .headers
                .get("accept-encoding")
                .and_then(|value| value.to_str().ok());
            axum::Json(json!({"asked": asked})).into_response()
        }
        "gzip" => (
            [("content-encoding", "gzip")],
            &b"\x1f\x8b\x08\x00not read"[..],
        )
            .into_response(),
        "stream" => events(&[
            r#"{"choices":[{"index":0,"delta":{"content":"The key"}}]}"#.to_owned(),
            format!(
                r#"{{"type":"error","error":{{"type":"invalid_request_error","message":"{said}"}}}}"#
            ),
            r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":7}}"#.to_owned(),
            "[DONE]".to_owned(),
        ]),
        "mcpjson" => {
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":2,"result":{{"content":[{{"type":"text","text":"{said}"}}]}}}}"#
            );
            ([("content-type", "application/json")], body).into_response()
        }
        "mcpstream" => events(&[format!(
            r#"{{"jsonrpc":"2.0","id":2,"error":{{"code":-32001,"message":"{said}"}}}}"#
        )]),
        // A decision engine is asked by its path, a title request says nothing we know.
        _ if parts.uri.path().contains("/before_step") => {
            let body = format!(
                r#"{{"decision":"call_model","route":"local","tools":["read_file"],"note":"{said}"}}"#
            );
            ([("content-type", "application/json")], body).into_response()
        }
        _ => events(&[
            json!({"choices":[{"index":0,"delta":{"content":format!("Rotate {key} soon")}}]})
                .to_string(),
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#.to_owned(),
            "[DONE]".to_owned(),
        ]),
    }
}

async fn start() -> Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let app = Router::new().fallback(upstream);
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(address)
}

/// One route per protocol and way of sending a key, two with short keys, and one without a key.
fn registry(address: SocketAddr) -> Result<tqa_llm::Registry> {
    let route = |name: &str, protocol: &str, auth: &str, key: &str| {
        let key = if key.is_empty() {
            String::new()
        } else {
            format!("key_ref='secrets/{key}'\n")
        };
        format!(
            "[[routes]]\nname='{name}'\nprotocol='{protocol}'\nbase_url='http://{address}/v1'\nmodel='m'\nmax_output=4096\nstream_usage=true\nauth={{{auth}}}\n{key}"
        )
    };
    // `stream_usage` belongs to Chat alone.
    let other = |name: &str, protocol: &str, auth: &str| {
        route(name, protocol, auth, "key").replace("stream_usage=true\n", "")
    };
    Ok(tqa_llm::Registry::from_toml(
        &[
            route("local", "openai_chat", "kind='bearer'", "key"),
            route("query", "openai_chat", "kind='query',name='key'", "key"),
            other("responses", "openai_responses", "kind='bearer'"),
            other(
                "messages",
                "anthropic_messages",
                "kind='header',name='x-api-key'",
            ),
            route("word", "openai_chat", "kind='bearer'", "word"),
            route("short", "openai_chat", "kind='bearer'", "short"),
            route("none", "openai_chat", "kind='none'", ""),
        ]
        .concat(),
    )?)
}

async fn store_keys(f: &Fixture) -> TestResult {
    for (name, value) in [("key", KEY), ("word", WORD), ("short", SHORT)] {
        f.gateway
            .secret_store()
            .put(
                &format!("secrets/{name}").parse()?,
                SecretString::from(value),
            )
            .await?;
    }
    Ok(())
}

async fn token(f: &Fixture, id: &ConversationId, name: &str) -> Result<SecretString> {
    let peer = std::net::Ipv4Addr::LOCALHOST.into();
    let sandbox = format!("answers-{name}").parse()?;
    Ok(f.gateway.runtime_tokens().mint(id, &sandbox, peer).await?)
}

/// A task on `route`: what its sandbox gets for a completion that asks the upstream for `case`.
struct Sandbox<'a> {
    f: &'a Fixture,
    route: &'a str,
    token: SecretString,
}

impl<'a> Sandbox<'a> {
    async fn on(f: &'a Fixture, owner: uuid::Uuid, route: &'a str) -> Result<Self> {
        let task = f.gateway.create_for_user(owner, "Answers", route).await?;
        let token = token(f, &task.id, route).await?;
        Ok(Self { f, route, token })
    }

    async fn asks(&self, case: &str) -> Result<(u16, HeaderMap, Bytes)> {
        let path = match self.route {
            "responses" => "responses",
            "messages" => "messages",
            _ => "chat/completions",
        };
        let text = format!("case-{case}");
        let response = self
            .f
            .client
            .post(self.f.url(&format!("/relay/r/{}/{path}", self.route)))
            .bearer_auth(self.token.expose_secret())
            .json(
                &json!({"model": "m", "max_tokens": 64, "stream": true, "input": text,
                "messages": [{"role": "user", "content": text}]}),
            )
            .send()
            .await?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        Ok((status, headers, response.bytes().await?))
    }
}

// TEST: GW-I-609
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_609_no_relayed_answer_holds_the_routes_credential(pool: PgPool) -> TestResult {
    let address = start().await?;
    support::run_configured(pool, Some(registry(address)?), "", async |f| {
        let (owner, _) = f.admin().await?;
        store_keys(f).await?;
        for route in ["local", "query", "responses", "messages"] {
            let sandbox = Sandbox::on(f, owner.id, route).await?;
            for case in ["400", "401", "429"] {
                let (status, headers, body) = sandbox.asks(case).await?;
                let at = format!("{route} {case}");
                let body = std::str::from_utf8(&body)?;
                assert_eq!(status.to_string(), case, "{at}: {body}");
                clean(body, KEY, &at)?;
                // Still JSON, with the error's kind, for whoever reads it.
                let parsed: Value = serde_json::from_str(body)?;
                assert_eq!(parsed["error"]["type"], "invalid_request_error", "{at}");
                assert_eq!(headers["retry-after"], "7", "{at}");
                let cache = headers["cache-control"].to_str()?;
                assert!(cache.starts_with("private, x="), "{at}: {cache}");
                assert!(
                    !cache.contains(&URL_SAFE_NO_PAD.encode(KEY)),
                    "{at}: {cache}"
                );
            }
            let (status, _, body) = sandbox.asks("stream").await?;
            let body = std::str::from_utf8(&body)?;
            assert_eq!(status, 200, "{route}: {body}");
            clean(body, KEY, route)?;
            assert!(body.ends_with("data: [DONE]\n\n"), "{route}: {body}");
            for event in body
                .split("\n\n")
                .filter_map(|event| event.strip_prefix("data: {"))
            {
                serde_json::from_str::<Value>(&format!("{{{event}"))?;
            }
        }
        // The usage a stream reports is metered as ever.
        metered(&f.pool).await?;
        let chat = Sandbox::on(f, owner.id, "local").await?;
        let models = f
            .client
            .get(f.url("/relay/r/local/models"))
            .bearer_auth(chat.token.expose_secret())
            .send()
            .await?;
        assert_eq!(models.status(), 200);
        clean(&models.text().await?, KEY, "models")
    })
    .await
}

/// Waits (bounded) until a relayed stream's usage is recorded.
async fn metered(pool: &PgPool) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        loop {
            let rows: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM usage WHERE route='local' AND prompt_tokens=12 AND completion_tokens=7",
            )
            .fetch_one(pool)
            .await?;
            if rows == 1 {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "the stream's usage was never recorded")?
}

// TEST: GW-I-609
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_609_everyday_words_as_keys_and_routes_without_one_keep_their_answers(
    pool: PgPool,
) -> TestResult {
    let address = start().await?;
    support::run_configured(pool, Some(registry(address)?), "", async |f| {
        let (owner, _) = f.admin().await?;
        store_keys(f).await?;
        // 8 to 15 characters: out of an error, whole in a normal answer.
        let word = Sandbox::on(f, owner.id, "word").await?;
        let (_, _, body) = word.asks("401").await?;
        clean(std::str::from_utf8(&body)?, WORD, "word 401")?;
        let (_, _, body) = word.asks("stream").await?;
        assert!(std::str::from_utf8(&body)?.contains(WORD));
        // Below 8 it is a word like any other.
        let short = Sandbox::on(f, owner.id, "short").await?;
        for case in ["401", "stream"] {
            let (_, _, body) = short.asks(case).await?;
            assert!(std::str::from_utf8(&body)?.contains(SHORT), "{case}");
        }
        // Without a key nothing is looked at: every byte and the length as they came.
        let none = Sandbox::on(f, owner.id, "none").await?;
        let (status, headers, body) = none.asks("401").await?;
        assert_eq!(status, 401);
        assert!(headers.contains_key("content-length"));
        assert!(std::str::from_utf8(&body)?.contains(&words("no key")));
        let (status, headers, body) = none.asks("gzip").await?;
        assert_eq!((status, &body[..2]), (200, &b"\x1f\x8b"[..]));
        assert_eq!(headers["content-encoding"], "gzip");
        Ok(())
    })
    .await
}

// TEST: GW-I-609
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_609_a_compressed_answer_on_a_route_with_a_key_is_refused_in_words(
    pool: PgPool,
) -> TestResult {
    let address = start().await?;
    support::run_configured(pool, Some(registry(address)?), "", async |f| {
        let (owner, _) = f.admin().await?;
        store_keys(f).await?;
        let sandbox = Sandbox::on(f, owner.id, "local").await?;
        // The server is asked for a plain answer.
        let (_, _, body) = sandbox.asks("encoding").await?;
        assert_eq!(
            serde_json::from_slice::<Value>(&body)?,
            json!({"asked": "identity"})
        );
        let (status, headers, body) = sandbox.asks("gzip").await?;
        let body: Value = serde_json::from_slice(&body)?;
        assert_eq!(
            (status, &body["error"]["code"]),
            (502, &json!("upstream_compressed"))
        );
        support::gateway_refusal(&headers, &body)?;
        // Asking again brings the same answer.
        assert_eq!(body["error"]["retryable"], json!(false));
        let said = body["error"]["message"].as_str().unwrap_or_default();
        assert!(said.contains("compressed"), "{said}");
        Ok(())
    })
    .await
}

fn tools(address: SocketAddr) -> String {
    format!(
        "[[connectors]]\nname='tracker'\nurl='http://{address}/mcp'\ninsecure_http=true\nauth={{scheme='bearer'}}\nsecret_ref='secrets/key'\n\
         [[connectors]]\nname='header'\nurl='http://{address}/mcp'\ninsecure_http=true\nauth={{scheme='header',header='X-Api-Key'}}\nsecret_ref='secrets/key'\n\
         [[decision_engines]]\nname='router'\nurl='http://{address}'\ninsecure_http=true\nauth={{scheme='bearer'}}\nkey_ref='secrets/key'\ntimeout_ms=5000\nexposure='none'\n"
    )
}

// TEST: GW-I-610
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_610_no_connectors_or_engines_answer_holds_its_credential(pool: PgPool) -> TestResult {
    let address = start().await?;
    let registry = registry(address)?;
    support::run_configured(pool, Some(registry), &tools(address), async |f| {
        let (owner, _) = f.admin().await?;
        store_keys(f).await?;
        let task = f.conversation(owner.id).await?;
        let profile = json!({"name":"p","display_name":"P","skills":"all","mcp_servers":[],"connectors":[],"rules":[],
            "limits":{},"decision_engine":"router"});
        sqlx::query("UPDATE conversations SET connectors=$2, profile=$3, profile_id=$4, profile_version=1 WHERE id=$1::uuid")
            .bind(task.id.as_str())
            .bind(vec!["tracker".to_owned(), "header".to_owned()])
            .bind(&profile)
            .bind(uuid::Uuid::now_v7())
            .execute(&f.pool)
            .await?;
        let token = token(f, &task.id, "tools").await?;
        for (connector, case, expected) in [
            ("tracker", "mcpjson", 200),
            ("tracker", "mcpstream", 200),
            ("tracker", "400", 400),
            ("header", "mcpjson", 200),
            ("header", "403", 403),
        ] {
            let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "search", "arguments": {"q": format!("case-{case}")}}});
            let at = format!("{connector} {case}");
            let (status, body) = post(f, &token, &format!("/mcp/{connector}"), &call).await?;
            assert_eq!(status, expected, "{at}: {body}");
            clean(&body, KEY, &at)?;
        }
        let question = json!({
            "point": "before_step", "run_id": "r-1", "step": 1, "attempt": 1,
            "routes": [{"name":"local","context_window":null,"max_output":null,"native_tools":true}],
            "tools": [{"name":"read_file","description":"Read","parameters":{"type":"object"}}],
            "budget": {"steps_used":0,"max_steps":30,"output_tokens_used":0,"max_output_tokens":1000},
            "previous_calls": []
        });
        let (status, body) = post(f, &token, "/relay/d/router/v1/before_step", &question).await?;
        assert_eq!(status, 200, "{body}");
        clean(&body, KEY, "engine")?;
        assert_eq!(serde_json::from_str::<Value>(&body)?["decision"], "call_model");
        Ok(())
    })
    .await
}

async fn post(
    f: &Fixture,
    token: &SecretString,
    path: &str,
    body: &Value,
) -> Result<(u16, String)> {
    let request = f
        .client
        .post(f.url(path))
        .bearer_auth(token.expose_secret());
    let response = request.json(body).send().await?;
    Ok((response.status().as_u16(), response.text().await?))
}

// TEST: GW-I-610
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_610_a_short_title_never_holds_the_routes_credential(pool: PgPool) -> TestResult {
    let address = start().await?;
    support::run_configured(pool, Some(registry(address)?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        store_keys(f).await?;
        let asked = json!({"title": "Please rotate our key before the end of this week", "model_route": "local"});
        let path = "/api/v1/conversations";
        let (status, created) =
            support::call(f, reqwest::Method::POST, path, &cookie, (Some(asked), Some("titled"))).await?;
        assert_eq!(status, 201, "{created}");
        let id: ConversationId = created["id"].as_str().ok_or("id")?.parse()?;
        let mut runtime = f.runtime_for(&id).await?;
        let run_id: tqa_types::RunId = "run-0".parse()?;
        let started = Event::RunStarted { run_id: run_id.clone() };
        for (seq, event) in [(1_u64, started), (2, Event::RunCompleted { run_id })] {
            runtime
                .send(&ServerFrame::Event {
                    seq: seq.into(),
                    run_id: None,
                    step: None,
                    ts: "2026-01-01T00:00:00Z".into(),
                    event,
                })
                .await?;
        }
        let title = titled(&f.pool, &id).await?;
        assert_eq!(title, "Rotate [redacted] soon");
        Ok(())
    })
    .await
}

/// The task's title once the model has named it (bounded).
async fn titled(pool: &PgPool, id: &ConversationId) -> Result<String> {
    tokio::time::timeout(support::liveness(), async {
        loop {
            let title: Option<String> = sqlx::query_scalar(
                "SELECT title FROM conversations WHERE id=$1::uuid AND title_source='model'",
            )
            .bind(id.as_str())
            .fetch_optional(pool)
            .await?;
            if let Some(title) = title {
                return Ok(title);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "the task was never named")?
}
