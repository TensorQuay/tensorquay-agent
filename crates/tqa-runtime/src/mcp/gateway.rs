//! A gateway connector reached through the gateway's MCP proxy (ADR-0031): MCP streamable
//! HTTP to `<gateway origin>/mcp/<connector>` with the runtime token, a bounded JSON-RPC client of our own. The URL is
//! derived here, never taken from the wire. Every `tools/call` names its journalled call in the `tqa-*` headers, without
//! which the proxy refuses ask-class calls. Failures keep the proxy's stable codes (§5a).

use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::StreamExt;
use reqwest::{
    Response, StatusCode,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tqa_tools::{LOOK_FIRST, ToolError};
use url::Url;

use super::{
    CallOutput, ListedTool, McpFailure,
    stdio::{MAX_LINE_BYTES, MAX_TOOLS_PER_SERVER, output},
};

/// The protocol version this client asks for (ADR-0011 decision 6). The remote answers `initialize` with the one it
/// speaks, and every later request names that one.
const PROTOCOL: &str = "2025-11-25";
/// The header that names the agreed version, on every request after `initialize`.
const VERSION_HEADER: &str = "mcp-protocol-version";
/// A version is a date; anything longer than this isn't repeated.
const MAX_VERSION_BYTES: usize = 32;
/// The proxy's session header (ADR-0031 decision 4).
const SESSION_HEADER: &str = "mcp-session-id";
/// The longest wait for a best-effort notice to the proxy: a cancellation or the session's DELETE. A stalled proxy then
/// cannot keep a timed-out call, or shutdown, waiting.
pub const NOTICE_BOUND: Duration = Duration::from_secs(5);
/// Concurrent calls per connector, matching the proxy's per-(conversation, connector) bound.
const CONCURRENT_CALLS: usize = 4;

/// A call that was sent and got no usable answer: the connector may have done it (GW-I-686).
pub(super) const ANSWER_LOST: &str = "connector_answer_lost";
/// The codes of a call that may have been done although it failed: these, and an answer too large to read. The gateway's
/// own `timeout` isn't one: it says so of what it does before it sends (the connector's key, its settings), while a call
/// it sent and that ran out of time is `connector_timeout`.
const IN_DOUBT: [&str; 3] = [
    ANSWER_LOST,
    "connector_answer_too_large",
    "connector_timeout",
];
/// What a gateway that is stopped in its order, as at every upgrade, answers to each request it still has, whether that
/// has gone out to the connector or not.
const RESTARTING: &str = "restarting";

/// Why one exchange with the proxy failed.
#[derive(Debug)]
enum Failure {
    /// The proxy forgot the session (a restart or the idle expiry): initialise again.
    SessionGone,
    /// A coded failure for the model.
    Coded(ToolError),
    /// The request was sent and no usable answer came, for the reason in words. Only a call is in doubt then: nothing is
    /// done by opening a session or asking for the tools.
    Lost(String),
    /// The connector's own JSON-RPC error.
    Upstream {
        /// The stable code.
        code: String,
        /// The connector's message, bounded.
        message: String,
    },
}

/// A failed connector call.
#[derive(Debug)]
pub enum CallFailure {
    /// The runtime's or the proxy's own failure, coded for the model.
    Coded(ToolError),
    /// A JSON-RPC error answer. The proxy relays a connector's errors verbatim, so its message is the connector's text
    /// (SEC-040).
    Upstream {
        /// The stable code.
        code: String,
        /// The message, at most 200 characters.
        message: String,
    },
}

impl CallFailure {
    /// The failure as the model gets it: an error answer's message goes in an untrusted-content block naming the
    /// registry's `server` and `tool`, and its code stays outside.
    #[must_use]
    pub fn into_tool_error(self, server: &str, tool: &str) -> ToolError {
        match self {
            Self::Coded(ToolError::Timeout) => ToolError::mcp(
                "timeout",
                &format!("the connector gave no answer in time. {LOOK_FIRST}"),
            ),
            Self::Coded(ToolError::Mcp { code, detail }) if IN_DOUBT.contains(&code.as_str()) => {
                ToolError::mcp(&code, &format!("{detail}. {LOOK_FIRST}"))
            }
            Self::Coded(error) => error,
            Self::Upstream { code, message } => {
                ToolError::mcp(&code, &super::tool::mark(server, tool, &message))
            }
        }
    }
}

impl From<ToolError> for CallFailure {
    fn from(error: ToolError) -> Self {
        Self::Coded(error)
    }
}

/// A connector reached through the gateway's MCP proxy.
pub struct GatewayServer {
    client: reqwest::Client,
    url: Url,
    token: SecretString,
    session: Mutex<Option<String>>,
    /// The version the remote answered `initialize` with; `None` before, or when its answer named none.
    version: Mutex<Option<HeaderValue>>,
    next_id: AtomicU64,
    tools: Vec<ListedTool>,
    calls: Semaphore,
    call_timeout: Duration,
}

impl GatewayServer {
    /// Connects to `<origin>/mcp/<connector>`: initialise, then list the tools, within `handshake`.
    ///
    /// # Errors
    /// Returns `ProtocolError` when the proxy cannot be reached or answers badly, `OverLimit` for too many tools, and
    /// `HandshakeTimeout` past the bound.
    pub async fn connect(
        origin: &Url,
        connector: &str,
        token: SecretString,
        handshake: Duration,
        call_timeout: Duration,
    ) -> Result<Self, McpFailure> {
        let mut url = origin.clone();
        url.set_path(&format!("/mcp/{connector}"));
        url.set_query(None);
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(handshake)
            .build()
            .map_err(|_| McpFailure::ProtocolError)?;
        let mut server = Self {
            client,
            url,
            token,
            session: Mutex::new(None),
            version: Mutex::new(None),
            next_id: AtomicU64::new(1),
            tools: Vec::new(),
            calls: Semaphore::new(CONCURRENT_CALLS),
            call_timeout,
        };
        let listed = tokio::time::timeout(handshake, async {
            server.initialize().await.map_err(refused)?;
            server.list().await
        })
        .await
        .map_err(|_| McpFailure::Refused("connector_timeout".into()))??;
        if listed.len() > MAX_TOOLS_PER_SERVER {
            return Err(McpFailure::OverLimit);
        }
        server.tools = listed;
        Ok(server)
    }

    /// The connector's tools as the proxy listed them (already filtered by the connector's list).
    #[must_use]
    pub fn tools(&self) -> &[ListedTool] {
        &self.tools
    }

    /// Calls a tool within the connector's call timeout; a lost session is initialised once more and the call retried.
    ///
    /// # Errors
    /// Returns the proxy's coded failure, `Timeout` or `Cancelled` (both tell the proxy to cancel), or a JSON-RPC
    /// error answer, whose message is the connector's text.
    pub async fn call(
        &self,
        tool: &str,
        arguments: Value,
        cancel: &CancellationToken,
    ) -> Result<CallOutput, CallFailure> {
        let _slot = self
            .calls
            .acquire()
            .await
            .map_err(|_| ToolError::Cancelled)?;
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":tool,"arguments":arguments}});
        let headers = HeaderMap::new();
        // Whether the call itself is on its way: not while a lost session is opened again.
        let sent = AtomicBool::new(true);
        let exchange = async {
            match self.request(&request, Some(id), &headers).await {
                Err(Failure::SessionGone) => {
                    sent.store(false, Ordering::SeqCst);
                    self.initialize().await.map_err(before_the_call)?;
                    sent.store(true, Ordering::SeqCst);
                    self.request(&request, Some(id), &headers)
                        .await
                        .map_err(failed)
                }
                other => other.map_err(failed),
            }
        };
        let answer = tokio::select! {
            answer = tokio::time::timeout(self.call_timeout, exchange) => answer,
            () = cancel.cancelled() => {
                self.notify_cancelled(id, "the run was cancelled").await;
                return Err(ToolError::Cancelled.into());
            }
        };
        let Ok(answer) = answer else {
            if !sent.load(Ordering::SeqCst) {
                return Err(before_the_call(Failure::Lost(String::new())));
            }
            self.notify_cancelled(id, "the call timed out").await;
            return Err(ToolError::Timeout.into());
        };
        Ok(output(&answer?.unwrap_or_default()))
    }

    /// Ends the proxy session (ADR-0031 decision 4), best effort and bounded by [`NOTICE_BOUND`].
    pub async fn close(&self) {
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(session) = session {
            let delete = self
                .client
                .delete(self.url.clone())
                .bearer_auth(self.token.expose_secret())
                .headers(self.agreed_version())
                .header(SESSION_HEADER, session)
                .send();
            let _ = tokio::time::timeout(NOTICE_BOUND, delete).await;
        }
    }

    /// The header naming the agreed version, for one request; empty while none is agreed.
    fn agreed_version(&self) -> HeaderMap {
        self.version
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .map(|version| (HeaderName::from_static(VERSION_HEADER), version))
            .into_iter()
            .collect()
    }

    /// Opens a session and agrees the version: `initialize` names none in its headers, as nothing is agreed yet
    /// (RT-I-088).
    async fn initialize(&self) -> Result<(), Failure> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.version
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let request = json!({"jsonrpc":"2.0","id":id,"method":"initialize","params":{
            "protocolVersion":PROTOCOL,"capabilities":{},
            "clientInfo":{"name":"tqa-runtime","version":env!("CARGO_PKG_VERSION")}}});
        let answer = self.request(&request, Some(id), &HeaderMap::new()).await?;
        *self.version.lock().unwrap_or_else(PoisonError::into_inner) =
            answer.as_ref().and_then(answered_version);
        let initialized = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        self.request(&initialized, None, &HeaderMap::new()).await?;
        Ok(())
    }

    async fn list(&self) -> Result<Vec<ListedTool>, McpFailure> {
        let mut tools = Vec::new();
        let mut cursor: Option<Value> = None;
        loop {
            let id = self.next_id.fetch_add(1, Ordering::SeqCst);
            let mut params = json!({});
            if let Some(cursor) = cursor.take() {
                params["cursor"] = cursor;
            }
            let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/list","params":params});
            let result = self
                .request(&request, Some(id), &HeaderMap::new())
                .await
                .map_err(refused)?
                .unwrap_or_default();
            let page = result["tools"].as_array().map_or(&[][..], Vec::as_slice);
            if tools.len() + page.len() > MAX_TOOLS_PER_SERVER {
                return Err(McpFailure::OverLimit);
            }
            tools.extend(page.iter().map(super::stdio::listed_tool));
            match result.get("nextCursor").filter(|next| !next.is_null()) {
                Some(next) => cursor = Some(next.clone()),
                None => return Ok(tools),
            }
        }
    }

    async fn notify_cancelled(&self, id: u64, reason: &str) {
        let notice = json!({"jsonrpc":"2.0","method":"notifications/cancelled",
            "params":{"requestId":id,"reason":reason}});
        let _ = tokio::time::timeout(NOTICE_BOUND, self.request(&notice, None, &HeaderMap::new()))
            .await;
    }

    /// Sends one JSON-RPC message; for a request, returns the matching response's result.
    async fn request(
        &self,
        message: &Value,
        id: Option<u64>,
        extra: &HeaderMap,
    ) -> Result<Option<Value>, Failure> {
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut builder = self
            .client
            .post(self.url.clone())
            .bearer_auth(self.token.expose_secret())
            .header("accept", "application/json, text/event-stream")
            .headers(self.agreed_version())
            .headers(extra.clone())
            .json(message);
        if let Some(session) = &session {
            builder = builder.header(SESSION_HEADER, session);
        }
        let response = builder.send().await.map_err(|error| {
            if error.is_connect() || error.is_builder() {
                unreachable()
            } else {
                Failure::Lost("the gateway's MCP proxy went away before it answered".into())
            }
        })?;
        if let Some(assigned) = response
            .headers()
            .get(SESSION_HEADER)
            .and_then(|value| value.to_str().ok())
        {
            *self.session.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(assigned.to_owned());
        }
        let status = response.status();
        if status == StatusCode::NOT_FOUND && session.is_some() {
            return Err(Failure::SessionGone);
        }
        if !status.is_success() {
            return Err(http_failure(&response));
        }
        let Some(id) = id else { return Ok(None) };
        if status == StatusCode::ACCEPTED {
            return Err(Failure::Lost(
                "the proxy accepted a request without answering it".into(),
            ));
        }
        let event_stream = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|kind| kind.starts_with("text/event-stream"));
        let answer = if event_stream {
            sse_answer(response, id).await?
        } else {
            let body = bounded_body(response).await?;
            serde_json::from_slice(&body).map_err(|_| malformed())?
        };
        rpc_result(&answer).map(Some)
    }
}

/// The protocol version an `initialize` answer names, as the header value of the requests after it. An answer that
/// names none, or something no version can be, gives `None`: the remote's text is never repeated blindly.
fn answered_version(answer: &Value) -> Option<HeaderValue> {
    let version = answer.get("protocolVersion")?.as_str()?;
    let plain = !version.is_empty()
        && version.len() <= MAX_VERSION_BYTES
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'));
    plain.then(|| HeaderValue::from_str(version).ok()).flatten()
}

/// A proxy HTTP error with its stable code; `rate_limited` names its Retry-After. The code comes only from the
/// gateway's own [`tqa_types::GATEWAY_ERROR_HEADER`], never the body, so an answer the proxy forwards can't pose as
/// one of the gateway's codes; without the header it is `mcp_error`. A server error without a code comes from neither the
/// gateway's refusals nor the connector, whose own are coded: the answer is lost.
fn http_failure(response: &Response) -> Failure {
    let status = response.status();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let code = response
        .headers()
        .get(tqa_types::GATEWAY_ERROR_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(tqa_types::gateway_error_code);
    let detail = match retry_after {
        Some(seconds) => format!(
            "the gateway's MCP proxy answered {}; retry after {seconds} s",
            status.as_u16()
        ),
        None => format!("the gateway's MCP proxy answered {}", status.as_u16()),
    };
    match code {
        Some(code) => Failure::Coded(ToolError::mcp(code, &detail)),
        None if status.is_server_error() => Failure::Lost(detail),
        None => Failure::Coded(ToolError::mcp("mcp_error", &detail)),
    }
}

/// Why the first contact with a connector failed, by the code a call would carry (RT-I-091).
fn refused(failure: Failure) -> McpFailure {
    match failure {
        Failure::Coded(ToolError::Mcp { code, .. }) | Failure::Upstream { code, .. } => {
            McpFailure::Refused(code)
        }
        // Told apart from a gateway that isn't there; nothing was asked for that could have been done.
        Failure::Lost(_) => McpFailure::Refused("mcp_error".into()),
        Failure::Coded(_) | Failure::SessionGone => McpFailure::ProtocolError,
    }
}

/// A JSON-RPC response's result, or its error with a stable code (§5a).
fn rpc_result(answer: &Value) -> Result<Value, Failure> {
    let Some(error) = answer.get("error") else {
        return Ok(answer["result"].clone());
    };
    let message: String = error["message"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    let code = match error["code"].as_i64() {
        Some(-32601) => "mcp_method_not_found".to_owned(),
        Some(-32602) => "mcp_invalid_params".to_owned(),
        _ => "mcp_error".to_owned(),
    };
    Err(Failure::Upstream { code, message })
}

/// The whole body, refused past one message's bound.
async fn bounded_body(response: Response) -> Result<Vec<u8>, Failure> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| malformed())?;
        if body.len() + chunk.len() > MAX_LINE_BYTES {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Reads server-sent events until the response to `id`; each event's data is bounded like a stdio line.
async fn sse_answer(response: Response, id: u64) -> Result<Value, Failure> {
    let mut pending = Vec::new();
    let mut data = String::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        pending.extend_from_slice(&chunk.map_err(|_| malformed())?);
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\n', '\r']);
            // A whole line is bounded too: one whose newline arrives in the chunk that crosses the bound never waits in
            // `pending` long enough for the check below.
            if line.len() > MAX_LINE_BYTES {
                return Err(too_large());
            }
            if let Some(message) = sse_line(line, &mut data, id) {
                return Ok(message);
            }
            if data.len() > MAX_LINE_BYTES {
                return Err(too_large());
            }
        }
        if pending.len() > MAX_LINE_BYTES {
            return Err(too_large());
        }
    }
    Err(Failure::Lost(
        "the proxy's event stream ended without an answer".into(),
    ))
}

/// Feeds one SSE line: a blank line ends an event, which is returned when it answers `id`; a `data:` line adds to it.
fn sse_line(line: &str, data: &mut String, id: u64) -> Option<Value> {
    if line.is_empty() {
        let message = serde_json::from_str::<Value>(data)
            .ok()
            .filter(|message| message["id"].as_u64() == Some(id));
        data.clear();
        return message;
    }
    if let Some(payload) = line.strip_prefix("data:") {
        if !data.is_empty() {
            data.push('\n');
        }
        data.push_str(payload.strip_prefix(' ').unwrap_or(payload));
    }
    None
}

/// A session that couldn't be opened again: the call itself wasn't sent, so nothing is in doubt.
fn before_the_call(failure: Failure) -> CallFailure {
    match failure {
        Failure::Lost(_) => failed(unreachable()),
        Failure::Coded(ToolError::Mcp { code, .. })
            if code == RESTARTING || IN_DOUBT.contains(&code.as_str()) =>
        {
            failed(unreachable())
        }
        other => failed(other),
    }
}

fn failed(failure: Failure) -> CallFailure {
    match failure {
        Failure::Coded(ToolError::Mcp { code, .. }) if code == RESTARTING => ToolError::mcp(
            ANSWER_LOST,
            "the gateway restarted before the connector's answer came",
        )
        .into(),
        Failure::Coded(error) => CallFailure::Coded(error),
        Failure::Lost(detail) => ToolError::mcp(ANSWER_LOST, &detail).into(),
        Failure::Upstream { code, message } => CallFailure::Upstream { code, message },
        Failure::SessionGone => {
            ToolError::mcp("mcp_error", "the proxy session was lost again").into()
        }
    }
}
fn unreachable() -> Failure {
    Failure::Coded(ToolError::mcp(
        "connector_unavailable",
        "the gateway's MCP proxy is unreachable",
    ))
}
fn malformed() -> Failure {
    Failure::Lost("the proxy's answer was malformed".into())
}
fn too_large() -> Failure {
    Failure::Coded(ToolError::mcp(
        "connector_answer_too_large",
        "the proxy's answer passed the 1 MiB message bound",
    ))
}
