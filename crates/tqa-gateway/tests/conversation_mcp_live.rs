//! GW-I-483: a task's MCP servers changed while it is idle (`PATCH /api/v1/conversations/{id}` `{mcp_servers}`) count
//! from its next message, also when its runtime is live. A catalogue server runs inside the sandbox, so the gateway
//! can't refuse its calls as the MCP proxy refuses a connector the task no longer lists: the runtime has to know.
//!
//! Right, seen from outside: the runtime that takes the next message was last told the servers the task has now.
//! Whether that came in a frame, by registering again or with a new sandbox is not this test's business. With the
//! servers untouched, the sandbox and its runtime stay (the control).
#[path = "support/fixture.rs"]
mod support;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, call, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CATALOGUE: &str = "[[mcp.servers]]\nname='docs'\ncommand='/usr/local/bin/docs-mcp'\nenabled_by_default=true\n\
    [[mcp.servers]]\nname='lint'\ncommand='/usr/local/bin/lint-mcp'\n";

/// The servers' names in `mcp` entries; an absent list is an empty one, as the runtime reads `session.config`.
fn names(mcp: &Value) -> Vec<String> {
    mcp.as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Waits for the person's message: the servers the runtime that took it was last told, and its sandbox. It is `live`,
/// or, once its link has ended, whichever runtime registers on the sandbox the task has then.
async fn taken(
    f: &Fixture,
    id: &ConversationId,
    live: Runtime,
) -> Result<(Vec<String>, tqa_gateway::SandboxId)> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    let mut told = names(&live.config["mcp"]);
    let mut live = Some(live);
    while tokio::time::Instant::now() < deadline {
        let Some(mut runtime) = live.take() else {
            // Not made yet, or refused while it is being retired: tried again.
            if let Ok(Ok(next)) =
                tokio::time::timeout(Duration::from_millis(500), f.runtime_of_sandbox(id)).await
            {
                told = names(&next.config["mcp"]);
                live = Some(next);
            } else {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            continue;
        };
        match runtime.try_action(Duration::from_millis(200)).await {
            Ok(Some(ClientFrame::UserMessage { .. })) => return Ok((told, runtime.sandbox)),
            Ok(frame) => {
                // A frame that names the servers replaces them; one that doesn't leaves them.
                if let Some(mcp) = serde_json::to_value(&frame)?.get("mcp") {
                    told = names(mcp);
                }
                live = Some(runtime);
            }
            // Its link ended.
            Err(_) => {}
        }
    }
    Err("the message reached no runtime".into())
}

/// A task with the servers `before` and a live, idle runtime; the person sends `change`, then a message. What the
/// runtime that took the message was last told, and whether it is on the same sandbox.
async fn next_message(f: &Fixture, before: &[&str], change: Value) -> Result<(Vec<String>, bool)> {
    let (owner, cookie) = f.admin().await?;
    let id = f.conversation(owner.id).await?.id;
    let path = format!("/api/v1/conversations/{id}");
    let start = (Some(json!({"mcp_servers": before})), Some("before"));
    let (status, body) = call(f, Method::PATCH, &path, &cookie, start).await?;
    assert_eq!(status, 200, "{body}");
    let live = f.runtime_for(&id).await?;
    assert_eq!(
        names(&live.config["mcp"]),
        before,
        "what it registered with"
    );
    let sandbox = live.sandbox.clone();
    let (status, body) = call(
        f,
        Method::PATCH,
        &path,
        &cookie,
        (Some(change), Some("change")),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let posted = f
        .action(
            &format!("{path}/messages"),
            &cookie,
            Some("message"),
            &json!({"text": "Go on."}),
        )
        .await?;
    assert_eq!(posted.status(), 202);
    let (told, on) = taken(f, &id, live).await?;
    Ok((told, on == sandbox))
}

// TEST: GW-I-483
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_a_server_taken_away_is_gone_at_the_next_message(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CATALOGUE, async |f| {
        let change = json!({"mcp_servers": ["docs"]});
        let (told, _) = next_message(f, &["docs", "lint"], change).await?;
        assert_eq!(told, ["docs"]);
        Ok(())
    })
    .await
}

// TEST: GW-I-483
// None left: an empty set must be told as one, not left out as "nothing changed".
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_the_last_server_taken_away_is_gone_at_the_next_message(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CATALOGUE, async |f| {
        let (told, _) = next_message(f, &["docs"], json!({"mcp_servers": []})).await?;
        assert_eq!(told, [""; 0]);
        Ok(())
    })
    .await
}

// TEST: GW-I-483
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_a_server_added_is_there_at_the_next_message(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CATALOGUE, async |f| {
        let change = json!({"mcp_servers": ["docs", "lint"]});
        let (told, _) = next_message(f, &["docs"], change).await?;
        assert_eq!(told, ["docs", "lint"]);
        Ok(())
    })
    .await
}

// TEST: GW-I-483
// A control: a change that names no servers leaves them, and the runtime on its sandbox takes the message.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_483_a_change_of_the_title_keeps_the_servers_and_the_sandbox(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CATALOGUE, async |f| {
        let got = next_message(f, &["docs", "lint"], json!({"title": "Totals"})).await?;
        assert_eq!(got, (vec!["docs".to_owned(), "lint".to_owned()], true));
        Ok(())
    })
    .await
}
