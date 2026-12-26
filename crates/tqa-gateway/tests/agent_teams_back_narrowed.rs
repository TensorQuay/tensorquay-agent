//! GW-I-482: a helper brought back with its files kept never goes on with what its lead has lost. The bring-back
//! narrows the helper's task (SEC-067); a runtime keeps the tools and servers of the session it registered with, so
//! the one that takes the round's turn must have been given the narrowed ones.
//!
//! Right, seen from outside: the round's turn reaches a runtime whose `session.config` carries what the helper's task
//! has now. Whether its old sandbox is replaced or its runtime registers again is not this test's business; with
//! nothing narrowed, the sandbox and its runtime stay (the control).
#[path = "support/agent_team.rs"]
mod agent_team;
#[path = "support/fixture.rs"]
mod support;
use agent_team::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CONFIG: &str = "[agent_teams]\nenabled = true\n\
                      [[mcp.servers]]\nname='docs'\ncommand='/usr/local/bin/docs-mcp'\n\
                      [[mcp.servers]]\nname='lint'\ncommand='/usr/local/bin/lint-mcp'\n";

/// What a task may use: its profile's tools and its servers.
type Has<'a> = (&'a [&'a str], &'a [&'a str]);

/// Gives `task` a copy of the profile `id` with these tools, and these servers.
async fn give(
    f: &Fixture,
    task: &ConversationId,
    id: Uuid,
    (tools, servers): Has<'_>,
) -> Result<()> {
    let profile = json!({"name": "analyst", "display_name": "Analyst", "tools": tools, "skills": "all",
        "mcp_servers": ["docs", "lint"], "connectors": [], "limits": {}});
    let servers: Vec<String> = servers.iter().map(|&name| name.to_owned()).collect();
    let changed = sqlx::query(
        "UPDATE conversations SET profile_id = $2, profile_version = 1, profile = $3, mcp_servers = $4 WHERE id = $1",
    )
    .bind(Uuid::parse_str(task.as_str())?)
    .bind(id)
    .bind(profile)
    .bind(servers)
    .execute(&f.pool)
    .await?;
    assert_eq!(changed.rows_affected(), 1);
    Ok(())
}

/// What a session was given: its tools and its servers' names.
fn given(config: &Value) -> Value {
    let servers: Vec<&Value> = config["mcp"]
        .as_array()
        .map(|servers| servers.iter().map(|server| &server["name"]).collect())
        .unwrap_or_default();
    json!({"tools": config["profile"]["tools"], "servers": servers})
}

async fn append(
    f: &Fixture,
    task: &ConversationId,
    (seq, run): (u64, Option<&str>),
    event: Event,
) -> Result<()> {
    let frame = ServerFrame::Event {
        seq: seq.into(),
        run_id: run.map(str::parse).transpose()?,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    };
    f.gateway.events().append(task, frame).await?;
    Ok(())
}

/// Round 1 over: the researcher's run is done and so is the researcher; the lead is in a person's follow-up, `r-5`.
async fn next_round(f: &Fixture, t: &Team) -> Result<()> {
    let ended = Event::RunCompleted {
        run_id: "r-2".parse()?,
    };
    append(f, &t.researcher.0, (2, Some("r-2")), ended).await?;
    sqlx::query(
        "UPDATE agent_team_members SET state = 'done' WHERE team_id = $1 AND name = 'researcher'",
    )
    .bind(t.id)
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "UPDATE agent_teams SET state = 'ended', stop_reason = 'done', \
         ended_at = CURRENT_TIMESTAMP - INTERVAL '5 seconds' WHERE id = $1",
    )
    .bind(t.id)
    .execute(&f.pool)
    .await?;
    let message = Event::MessageUser {
        text: "Another pass, please.".into(),
        attachments: Vec::new(),
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
    };
    append(f, &t.lead.0, (2, None), message).await?;
    f.gateway
        .events()
        .append(&t.lead.0, support::started(3, "r-5")?)
        .await?;
    RUNS.lock()
        .map_err(|_| "runs")?
        .insert(t.lead.1.clone(), "r-5".to_owned());
    Ok(())
}

/// Waits for the round's turn and answers with the runtime that took it: `old`, or, once its link has ended, whichever
/// runtime registers on the sandbox the task has then.
async fn taker(f: &Fixture, task: &ConversationId, old: Runtime) -> Result<Runtime> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    let mut live = Some(old);
    while tokio::time::Instant::now() < deadline {
        let Some(mut runtime) = live.take() else {
            // Not made yet, or refused while it is being retired: tried again.
            if let Ok(Ok(next)) =
                tokio::time::timeout(Duration::from_millis(500), f.runtime_of_sandbox(task)).await
            {
                live = Some(next);
            } else {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            continue;
        };
        match runtime.try_action(Duration::from_millis(200)).await {
            Ok(Some(ClientFrame::UserMessage { .. })) => return Ok(runtime),
            Ok(_) => live = Some(runtime),
            // Its link ended.
            Err(_) => {}
        }
    }
    Err("the round's turn reached no runtime".into())
}

/// The researcher and its lead have `before`; its sandbox lives; the lead then has `after` and brings it back with its
/// files kept. What the session that takes the round's turn was given, and whether it is the same sandbox.
async fn brought_back(f: &Fixture, before: Has<'_>, after: Has<'_>) -> Result<(Value, bool)> {
    back(f, (before, after), false).await
}

/// As [`brought_back`], a watcher of the helper's running meanwhile.
async fn brought_back_watching(
    f: &Fixture,
    before: Has<'_>,
    after: Has<'_>,
) -> Result<(Value, bool)> {
    back(f, (before, after), true).await
}

async fn back(
    f: &Fixture,
    (before, after): (Has<'_>, Has<'_>),
    watching: bool,
) -> Result<(Value, bool)> {
    let mut t = team(f).await?;
    let (lead, helper) = (t.lead.0.clone(), t.researcher.0.clone());
    let profile = Uuid::now_v7();
    give(f, &lead, profile, before).await?;
    give(f, &helper, profile, before).await?;
    // The team's fixture connects its runtimes first: the researcher's registers again, now given `before`.
    t.runtimes.remove(1).close().await?;
    let old = f.runtime_for(&helper).await?;
    assert_eq!(
        given(&old.config),
        json!({"tools": before.0, "servers": before.1}),
        "its session in round 1"
    );
    let sandbox = old.sandbox.clone();
    next_round(f, &t).await?;
    if watching {
        let started = ServerFrame::Event {
            seq: 3.into(),
            run_id: None,
            step: None,
            ts: time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
            event: Event::WatcherStarted {
                watcher: "w1".into(),
                command: "tail -f chat.log".into(),
            },
        };
        f.gateway.events().append(&helper, started).await?;
    }
    give(f, &lead, profile, after).await?;
    let request = f
        .client
        .post(f.url("/runtime/teams/members"))
        .bearer_auth(&t.lead.1)
        .header("idempotency-key", "r-5:c-1")
        .header("x-tqa-run-id", "r-5")
        .json(&json!({"role": "researcher", "workspace": "own_copy", "files": "keep",
            "brief": {"objective": "Check the totals.", "output": "A table.", "boundaries": "Read only."}}));
    let (status, body) = support::send_retrying(request).await?;
    assert_eq!(
        (status, &body["brought_back"], &body["files"]),
        (201, &json!(true), &json!("keep")),
        "{body}"
    );
    let taker = taker(f, &helper, old).await?;
    Ok((given(&taker.config), taker.sandbox == sandbox))
}

// TEST: GW-I-482
// The person took a server from the lead between the rounds, as `PATCH /api/v1/conversations/{id}` does.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_482_a_helper_brought_back_loses_a_server_its_lead_has_lost(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, CONFIG, async |f| {
        let tools: &[&str] = &["shell", "read_file"];
        let (given, _) = brought_back(f, (tools, &["docs", "lint"]), (tools, &["docs"])).await?;
        assert_eq!(
            given,
            json!({"tools": tools, "servers": ["docs"]}),
            "what the runtime that took the round's turn may use"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-482
// The lead's copy of its profile narrowed, written to the store: no route changes a lead's copy today. It holds the rule
// for the day one does, as SEC-067's own case does.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_482_a_helper_brought_back_loses_a_tool_its_lead_has_lost(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, CONFIG, async |f| {
        let servers: &[&str] = &["docs"];
        let (given, same) = brought_back(
            f,
            (&["shell", "read_file"], servers),
            (&["read_file"], servers),
        )
        .await?;
        assert_eq!(
            given,
            json!({"tools": ["read_file"], "servers": servers}),
            "what the runtime that took the round's turn may use"
        );
        assert!(!same, "a runtime takes no other tools in its sandbox");
        Ok(())
    }))
    .await
}

// TEST: GW-I-482
// The same with a watcher of the helper's running: the right to a tool was taken away, so its sandbox goes all the same
// (GW-I-605 names that end), and the helper is told that its watcher ended.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_482_a_lost_tool_ends_a_helpers_watcher_and_says_so(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, CONFIG, async |f| {
        let servers: &[&str] = &["docs"];
        let (given, same) = brought_back_watching(
            f,
            (&["shell", "read_file"], servers),
            (&["read_file"], servers),
        )
        .await?;
        assert_eq!(given["tools"], json!(["read_file"]));
        assert!(!same, "a runtime takes no other tools in its sandbox");
        let told: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM idempotency WHERE key LIKE 'watchers-ended:%'",
        )
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(told, 1, "nobody was told of the watcher's end");
        Ok(())
    }))
    .await
}

// TEST: GW-I-482
// A control: the lead has what it had, so the helper's sandbox stays and its runtime takes the turn.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_482_a_helper_brought_back_unchanged_keeps_its_sandbox(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, CONFIG, async |f| {
        let has: Has<'_> = (&["shell", "read_file"], &["docs", "lint"]);
        let got = brought_back(f, has, has).await?;
        assert_eq!(got, (json!({"tools": has.0, "servers": has.1}), true));
        Ok(())
    }))
    .await
}
