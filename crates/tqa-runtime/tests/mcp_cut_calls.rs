//! RT-I-127, RT-I-128: a call of a connector or a tool server that was sent and never answered may have been done all
//! the same. The model is told so and told to look first, so that it doesn't book or file a thing twice. A call that was
//! refused before it went out, or answered, says nothing of the kind. A run that ends while its call is under way closes
//! the call itself, with words of its own (CORE-U-115).
#![cfg(target_os = "linux")]
#[path = "support/mcp_proxy.rs"]
mod mcp_proxy;
use mcp_proxy::*;
use std::{error::Error, sync::Arc, time::Duration};

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tqa_runtime::{SupervisedGroups, testing::McpSupervisor};
use tqa_tools::{ToolContext, ToolRegistry};

/// What the model reads after the reason, in each of these cases.
const LOOK_FIRST: &str =
    "It may have been done all the same: look first, then decide whether to do it again.";

fn tools_context(workspace: &std::path::Path) -> Result<ToolContext, Box<dyn Error>> {
    let clock = tqa_testkit::FakeClock::new();
    Ok(ToolContext {
        workspace: tqa_tools::WorkspaceRoot::open(workspace)?,
        cancel: CancellationToken::new(),
        clock: Arc::new(clock.clone()),
        sleeper: Arc::new(tqa_testkit::FakeSleeper::new(clock)),
        env_allow: vec![],
        limits: tqa_tools::ToolLimits::RECOMMENDED,
        memory: None,
    })
}

/// Calls `tool` of the one server `server`, as a run does; gives what the model reads.
async fn read_by_the_model(
    server: Value,
    origin: Option<url::Url>,
    (tool, arguments): (&str, Value),
) -> Result<String, Box<dyn Error>> {
    let mut supervisor = McpSupervisor::new(
        SupervisedGroups::default(),
        HANDSHAKE,
        origin.map(|origin| (origin, token())),
    );
    supervisor
        .configure(&[serde_json::from_value(server)?])
        .await;
    let workspace = tempfile::tempdir()?;
    let mut registry = ToolRegistry::new();
    supervisor
        .prepare_run(&mut registry, workspace.path())
        .await;
    let cx = tools_context(workspace.path())?;
    let read = match registry
        .get(tool)
        .ok_or("the tool")?
        .call(arguments, &cx)
        .await
    {
        Ok(output) => output.text,
        Err(error) => error.model_message(),
    };
    supervisor.stop_all().await;
    Ok(read)
}

async fn connector(answer: Answerer) -> Result<String, Box<dyn Error>> {
    let (origin, _) = proxy(handshake_then(move |seen: &Seen, _| {
        answer(seen.body["id"].clone())
    }))
    .await?;
    connector_at(origin).await
}

async fn connector_at(origin: url::Url) -> Result<String, Box<dyn Error>> {
    let server = json!({"name":"tracker","call_timeout_seconds":1,
        "transport":{"kind":"gateway","connector":"tracker"}});
    let call = ("mcp.tracker.search", json!({"q":"x"}));
    read_by_the_model(server, Some(origin), call).await
}

/// How a gateway goes away under a connector it has just served, as at every upgrade.
#[derive(Clone, Copy)]
enum Goes {
    /// It takes the call whole and ends without a word.
    WithTheCall,
    /// It is gone before the call: nobody listens.
    BeforeIt,
}

/// What `socket` asks for, looked at without taking it: `serve` reads it itself.
async fn asks_for(socket: &tokio::net::TcpStream) -> std::io::Result<String> {
    let mut seen = vec![0; 16 * 1024];
    loop {
        let length = socket.peek(&mut seen).await?;
        let text = String::from_utf8_lossy(&seen[..length]).into_owned();
        if length == 0 || text.contains("\"method\"") {
            return Ok(text);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A gateway that serves the handshake and the list, and then goes.
async fn goes_away(how: Goes) -> Result<url::Url, Box<dyn Error>> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = url::Url::parse(&format!("http://{}", listener.local_addr()?))?;
    let script = handshake_then(|_, _| refusal(500, "never asked"));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let Ok(asked) = asks_for(&socket).await else {
                return;
            };
            if asked.contains("tools/call") {
                let _ = read_request(&mut socket).await;
                return;
            }
            let listed = asked.contains("tools/list");
            serve(socket, script.clone(), Arc::default()).await;
            if listed && matches!(how, Goes::BeforeIt) {
                return;
            }
        }
    });
    Ok(origin)
}

fn late(id: &Value) -> Answer {
    let mut answer = json_answer(200, &json!({"jsonrpc":"2.0","id":id,"result":{}}));
    answer.delay = Duration::from_secs(30);
    answer
}

fn stream(body: String) -> Answer {
    Answer {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        body: body.into_bytes(),
        delay: Duration::ZERO,
        split: None,
    }
}

// TEST: RT-I-127
#[tokio::test]
async fn rt_i_127_a_connector_call_without_an_answer_may_have_been_done() -> TestResult {
    let cases: Vec<(&str, Answerer)> = vec![
        ("the time limit, here", Box::new(|id| late(&id))),
        (
            "the time limit, at the gateway",
            Box::new(|_| refusal(504, "connector_timeout")),
        ),
        // Stopped in its order, as at every upgrade, the gateway answers each request it still has itself.
        (
            "the gateway restarts in the middle of it",
            Box::new(|_| refusal(503, "restarting")),
        ),
        (
            "taken by the gateway, and no answer in it",
            Box::new(|_| Answer {
                status: 202,
                headers: vec![],
                body: vec![],
                delay: Duration::ZERO,
                split: None,
            }),
        ),
        (
            "no usable answer for the gateway",
            Box::new(|_| refusal(502, "connector_answer_lost")),
        ),
        (
            "an answer too large for the gateway",
            Box::new(|_| refusal(502, "connector_answer_too_large")),
        ),
        (
            "an answer too large, here",
            Box::new(|id| {
                let text = "x".repeat(2 * 1024 * 1024);
                json_answer(
                    200,
                    &json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":text}]}}),
                )
            }),
        ),
        (
            "an answer cut in the middle",
            Box::new(|id| {
                let mut answer = json_answer(200, &json!({"jsonrpc":"2.0","id":id,"result":{}}));
                answer.body.truncate(answer.body.len() / 2);
                answer
            }),
        ),
        (
            "a stream that ends without the answer",
            Box::new(|_| stream(": working\n\n".to_owned())),
        ),
    ];
    let mut silent = Vec::new();
    for (name, answer) in cases {
        let read = connector(answer).await?;
        // The page reads the code, and has a sentence for these.
        let known = [
            "connector_answer_lost: ",
            "connector_answer_too_large: ",
            "connector_timeout: ",
            "timeout: ",
        ];
        if !read.ends_with(LOOK_FIRST) || !known.iter().any(|code| read.starts_with(code)) {
            silent.push(format!("{name}: {read}"));
        }
    }
    // The server is restarted while the call is on its way.
    let read = connector_at(goes_away(Goes::WithTheCall).await?).await?;
    if !read.ends_with(LOOK_FIRST) {
        silent.push(format!("the gateway goes with the call: {read}"));
    }
    assert!(silent.is_empty(), "no word to look first: {silent:#?}");
    Ok(())
}

// TEST: RT-I-127
/// The guard: these calls were never made, or were answered, so nothing is in doubt.
#[tokio::test]
async fn rt_i_127_a_refused_or_answered_call_is_in_no_doubt() -> TestResult {
    let mut cases: Vec<Answerer> = Vec::new();
    for code in [
        "connector_credential_missing",
        "connector_credential_rejected",
        "connector_not_allowed",
        "connector_busy",
        // Never reached (GW-I-686).
        "connector_unavailable",
        "rate_limited",
        "key_use_unrecorded",
        // The gateway's own bound on what it does before it sends.
        "timeout",
    ] {
        cases.push(Box::new(move |_| refusal(403, code)));
    }
    cases.push(Box::new(|id| {
        json_answer(
            200,
            &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"no such project"}}),
        )
    }));
    cases.push(Box::new(|id| {
        json_answer(
            200,
            &json!({"jsonrpc":"2.0","id":id,
                "result":{"content":[{"type":"text","text":"done"}]}}),
        )
    }));
    for answer in cases {
        let read = connector(answer).await?;
        assert!(!read.contains("may have been done"), "{read}");
    }
    // Its session is gone and can't be opened again in time: the call itself is still here.
    let refused = handshake_then(|_, _| refusal(404, "not_found"));
    let stuck: Script = Arc::new(move |seen: &Seen, index| {
        let mut answer = refused(seen, index);
        if index > 0 && seen.body["method"] == "initialize" {
            answer.delay = Duration::from_secs(30);
        }
        answer
    });
    let (origin, _) = proxy(stuck).await?;
    let read = connector_at(origin).await?;
    assert!(read.starts_with("connector_unavailable: "), "{read}");
    assert!(!read.contains("may have been done"), "{read}");
    // Nor when the gateway restarts while the session is opened again.
    let refused = handshake_then(|_, _| refusal(404, "not_found"));
    let restarts: Script = Arc::new(move |seen: &Seen, index| {
        if index > 0 && seen.body["method"] == "initialize" {
            return refusal(503, "restarting");
        }
        refused(seen, index)
    });
    let (origin, _) = proxy(restarts).await?;
    let read = connector_at(origin).await?;
    assert!(!read.contains("may have been done"), "{read}");
    // Nobody listened, so it never went out.
    let read = connector_at(goes_away(Goes::BeforeIt).await?).await?;
    assert!(read.starts_with("connector_unavailable: "), "{read}");
    assert!(!read.contains("may have been done"), "{read}");
    Ok(())
}

async fn tool_server((tool, arguments): (&str, Value)) -> Result<String, Box<dyn Error>> {
    let command = env!("CARGO_BIN_EXE_tqa-fake-mcp");
    let server = json!({"name":"fake","call_timeout_seconds":1,
        "transport":{"kind":"stdio","command":command,"env":{}}});
    read_by_the_model(server, None, (tool, arguments)).await
}

// TEST: RT-I-128
#[tokio::test]
async fn rt_i_128_a_tool_servers_call_without_an_answer_may_have_been_done() -> TestResult {
    let slow = || ("mcp.fake.slow", json!({"ms": 5000}));
    let mut silent = Vec::new();
    for (name, read) in [
        ("the time limit", tool_server(slow()).await?),
        (
            "the server ends in the call",
            tool_server(("mcp.fake.crash", json!({}))).await?,
        ),
    ] {
        if !read.ends_with(LOOK_FIRST) {
            silent.push(format!("{name}: {read}"));
        }
    }
    assert!(silent.is_empty(), "no word to look first: {silent:#?}");
    // The page reads the code: `mcp_server_exited` is one that never got the call.
    let crashed = tool_server(("mcp.fake.crash", json!({}))).await?;
    assert!(crashed.starts_with("connector_answer_lost: "), "{crashed}");
    // The guard: a call it answered, well or not.
    for call in [
        ("mcp.fake.echo", json!({"text": "hello"})),
        ("mcp.fake.fail", json!({})),
    ] {
        let read = tool_server(call).await?;
        assert!(!read.contains("may have been done"), "{read}");
    }
    Ok(())
}
