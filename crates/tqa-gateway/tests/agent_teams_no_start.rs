//! A helper whose environment never starts (ADR-0034, found on 1 Jan 2027: the turn with its brief was dropped with the
//! start, the helper read as working for good, its lead heard nothing, and the next message started it without the
//! brief).
//! - GW-I-840: it is failed at once, and its lead is told once, in words with the reason.
//! - GW-I-841: its lead's next message starts it with the brief first; each message is one try, never a loop.
//! - GW-I-842: so does a person's message: the brief goes first, then their words.
//! - GW-I-843: started again with `start_member`, it gets the new brief as its first turn.
//! - GW-I-844: a gateway that ended between the dropped turn and the helper's state does both at its next pass, once.
//! - GW-I-851: in a full workspace, which takes no turn that no person sent, the person's message goes as to any task, and the
//!   brief once there is room.
//! - GW-I-845: its lead hears of a second failed start too, and is told not to wait for the helper.
//! - GW-I-863: its brief is kept as long as its team runs, however long ago the start failed, and comes once. GW-I-864: a try is
//!   never given the key of an earlier one.
//! - GW-I-868: a given-up wake whose try for a newer message was refused is tried again by the clock. GW-I-869: that it was given up
//!   is known as long as its team runs.
//! - GW-I-866: a wake that its runtime is too old for waits for its next try, though an environment runs.
//! - GW-I-846: a wake that was dropped with a failed start goes again, after a pause or for a new message; it kept its key,
//!   and no later message woke anybody.
#[path = "support/fixture.rs"]
mod support;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const ENABLED: &str = "[agent_teams]\nenabled = true\n";
const OBJECTIVE: &str = "Find the Q3 revenue by region.";

/// A lead in its run, with its runtime connected, and a researcher on its own copy whose first start failed.
struct Broken {
    lead: Uuid,
    token: String,
    cookie: String,
    helper: ConversationId,
    /// Held: its link keeps the lead's environment.
    _runtime: support::runtime::Runtime,
}

async fn broken(f: &Fixture) -> Result<Broken> {
    f.admin().await?;
    let (person, cookie) = f.member("owner@example.invalid").await?;
    let conversation = f.conversation(person.id).await?;
    let runtime = f.runtime(&conversation).await?;
    f.gateway
        .events()
        .append(&conversation.id, support::started(1, "r-1")?)
        .await?;
    let token = f
        .backend
        .token(&conversation.id)
        .ok_or("token")?
        .expose_secret()
        .to_owned();
    f.backend.fail_create.store(true, Ordering::SeqCst);
    let started = start(f, &token, "r-1:c-1", OBJECTIVE).await?;
    let helper: ConversationId = started["member"]["conversation"]
        .as_str()
        .ok_or("conversation")?
        .parse()?;
    until("the first turn is dropped", async || {
        Ok(dropped(f, &helper).await? == 1)
    })
    .await?;
    Ok(Broken {
        lead: Uuid::parse_str(conversation.id.as_str())?,
        token,
        cookie,
        helper,
        _runtime: runtime,
    })
}

/// Posts as the lead's runtime, sent again under the same key while the store is busy, as the runtime's client does.
async fn lead_posts(
    f: &Fixture,
    (token, key): (&str, &str),
    path: &str,
    body: &Value,
) -> Result<Value> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        let response = f
            .client
            .post(f.url(path))
            .bearer_auth(token)
            .header("idempotency-key", key)
            .header("x-tqa-run-id", "r-1")
            .json(body)
            .send()
            .await?;
        let status = response.status();
        let answer: Value = response.json().await?;
        if status == 503 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        }
        assert_eq!(status, 201, "{answer}");
        return Ok(answer);
    }
}

async fn start(f: &Fixture, token: &str, key: &str, objective: &str) -> Result<Value> {
    let body = json!({
        "role": "researcher", "workspace": "own_copy",
        "brief": {"objective": objective, "output": "A table.", "boundaries": "Don't edit the reports."},
    });
    lead_posts(f, (token, key), "/runtime/teams/members", &body).await
}

async fn lead_writes(f: &Fixture, token: &str, key: &str, text: &str) -> TestResult {
    let body = json!({"type": "assign", "to": "researcher", "text": text});
    lead_posts(f, (token, key), "/runtime/teams/messages", &body).await?;
    Ok(())
}

/// Waits, bounded, until `ready` holds.
async fn until<F: AsyncFn() -> Result<bool>>(what: &str, ready: F) -> TestResult {
    let deadline = tokio::time::Instant::now() + support::liveness();
    while !ready().await? {
        if tokio::time::Instant::now() > deadline {
            return Err(format!("timed out: {what}").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// How many turns with a brief were dropped for `helper`.
async fn dropped(f: &Fixture, helper: &ConversationId) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND execution_status = 'failed' \
         AND (key LIKE 'team-start:%' OR key LIKE 'team-round:%')",
    )
    .bind(Uuid::parse_str(helper.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

async fn state(f: &Fixture, helper: &ConversationId) -> Result<(String, bool)> {
    Ok(sqlx::query_as(
        "SELECT state, failed_run FROM agent_team_members WHERE conversation_id = $1",
    )
    .bind(Uuid::parse_str(helper.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

/// What the lead was told about its helper's failures, oldest first.
async fn told(f: &Fixture, lead_task: Uuid) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT m.body->>'text' FROM channel_messages m JOIN agent_teams t ON t.channel_id = m.channel_id \
         WHERE t.lead_conversation = $1 AND m.type = 'notice' AND m.body->>'kind' = 'member_failed' \
         AND m.body->>'member' = 'researcher' ORDER BY m.seq",
    )
    .bind(lead_task)
    .fetch_all(&f.pool)
    .await?)
}

/// The turn that `runtime` gets next: its text, and the brief's objective when it carries one.
async fn turn(runtime: &mut support::runtime::Runtime) -> Result<(String, Option<String>)> {
    let ClientFrame::UserMessage {
        text, lead_brief, ..
    } = runtime.action().await?
    else {
        return Err("not a message".into());
    };
    Ok((text, lead_brief.map(|given| given.brief.objective)))
}

/// The environment can start again.
fn mended(f: &Fixture) {
    f.backend.fail_create.store(false, Ordering::SeqCst);
}

/// `helper`'s run `m-1` starts and ends, as its runtime reports it.
async fn runs(f: &Fixture, helper: &ConversationId) -> TestResult {
    f.gateway
        .events()
        .append(helper, support::started(1, "m-1")?)
        .await?;
    let frame = ServerFrame::Event {
        seq: 2.into(),
        run_id: Some("m-1".parse()?),
        step: None,
        ts: "2026-01-01T00:00:01Z".into(),
        event: Event::RunCompleted {
            run_id: "m-1".parse()?,
        },
    };
    f.gateway.events().append(helper, frame).await?;
    Ok(())
}

// TEST: GW-I-840
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_840_a_helper_whose_environment_never_started_is_failed_and_its_lead_is_told_why(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        until("the helper is failed", async || {
            Ok(state(f, &b.helper).await? == ("failed".to_owned(), true))
        })
        .await?;
        until("the lead is told", async || Ok(!told(f, b.lead).await?.is_empty())).await?;
        // Passes later it is still told once.
        f.gateway.reconcile_agent_teams_now().await?;
        tokio::time::sleep(Duration::from_secs(6)).await;
        f.gateway.reconcile_agent_teams_now().await?;
        let told = told(f, b.lead).await?;
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(
            told[0],
            "Helper researcher couldn't start: its environment didn't start. It hasn't read its brief yet. A message to \
             it starts it again, with its brief first."
        );
        assert_eq!(state(f, &b.helper).await?, ("failed".to_owned(), true));
        Ok(())
    }))
    .await
}

// TEST: GW-I-841
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_841_its_leads_message_starts_it_with_the_brief_first(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        mended(f);
        lead_writes(f, &b.token, "r-1:c-2", "Round half up.").await?;
        until("its environment starts", async || {
            Ok(f.backend.created(&b.helper).is_some())
        })
        .await?;
        f.forget_runtime(&b.helper)?;
        let mut runtime = f.runtime_for(&b.helper).await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(brief.as_deref(), Some(OBJECTIVE), "the brief first: {text}");
        assert!(text.starts_with("You are researcher, a helper"), "{text}");
        // Its lead's message is still unread, so it is woken for it after its run, as for any other.
        runs(f, &b.helper).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(brief, None, "the brief once: {text}");
        assert!(
            text.starts_with("New messages from your lead since message"),
            "{text}"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-841
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_841_each_message_is_one_more_try_while_nothing_starts(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        for message in 1..=2_i64 {
            lead_writes(
                f,
                &b.token,
                &format!("r-1:c-{}", message + 1),
                "Are you there?",
            )
            .await?;
            until("the next try failed too", async || {
                Ok(dropped(f, &b.helper).await? == 1 + message)
            })
            .await?;
            // Nothing new was written: no pass and no sweep tries again by itself.
            for _ in 0..3 {
                f.gateway.reconcile_agent_teams_now().await?;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            assert_eq!(
                dropped(f, &b.helper).await?,
                1 + message,
                "after message {message}"
            );
        }
        assert_eq!(state(f, &b.helper).await?, ("failed".to_owned(), true));
        Ok(())
    }))
    .await
}

// TEST: GW-I-842
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_842_a_persons_message_starts_it_with_the_brief_first(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        until("the helper is failed", async || {
            Ok(state(f, &b.helper).await? == ("failed".to_owned(), true))
        })
        .await?;
        mended(f);
        let path = format!("/api/v1/conversations/{}/messages", b.helper);
        let sent = f
            .action(
                &path,
                &b.cookie,
                Some("p-1"),
                &json!({"text": "Only the north, please."}),
            )
            .await?;
        assert_eq!(sent.status(), 202);
        until("its environment starts", async || {
            Ok(f.backend.created(&b.helper).is_some())
        })
        .await?;
        f.forget_runtime(&b.helper)?;
        let mut runtime = f.runtime_for(&b.helper).await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(brief.as_deref(), Some(OBJECTIVE), "the brief first: {text}");
        runs(f, &b.helper).await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!((text.as_str(), brief), ("Only the north, please.", None));
        Ok(())
    }))
    .await
}

// TEST: GW-I-843
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_843_started_again_it_gets_its_new_brief_as_its_first_turn(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        until("the helper is failed", async || {
            Ok(state(f, &b.helper).await? == ("failed".to_owned(), true))
        })
        .await?;
        mended(f);
        let again = start(f, &b.token, "r-1:c-2", "Find the Q4 revenue by region.").await?;
        assert_eq!(
            again["member"]["conversation"],
            json!(b.helper.as_str()),
            "the same helper, not a second one: {again}"
        );
        until("its environment starts", async || {
            Ok(f.backend.created(&b.helper).is_some())
        })
        .await?;
        f.forget_runtime(&b.helper)?;
        let mut runtime = f.runtime_for(&b.helper).await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(
            brief.as_deref(),
            Some("Find the Q4 revenue by region."),
            "{text}"
        );
        assert_eq!(
            told(f, b.lead).await?.len(),
            1,
            "the first failure's notice and no other"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-844
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_844_a_drop_cut_short_by_the_gateways_end_is_finished_by_the_next_pass(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        until("the lead is told", async || Ok(told(f, b.lead).await?.len() == 1)).await?;
        for (pass, left) in ["working", "queued", "starting"].into_iter().enumerate() {
            // As the gateway's end between the two left it: the turn dropped, the helper as it was before.
            sqlx::query(
                "UPDATE agent_team_members SET state = $2, failed_run = false, failures = 0 WHERE conversation_id = $1",
            )
            .bind(Uuid::parse_str(b.helper.as_str())?)
            .bind(left)
            .execute(&f.pool)
            .await?;
            until(left, async || {
                Ok(state(f, &b.helper).await? == ("failed".to_owned(), true))
            })
            .await?;
            tokio::time::sleep(Duration::from_secs(6)).await;
            assert_eq!(told(f, b.lead).await?.len(), pass + 2, "told once more for {left}");
        }
        assert_eq!(dropped(f, &b.helper).await?, 1, "and nothing was started for it");
        Ok(())
    }))
    .await
}

// TEST: GW-I-845
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_845_after_a_second_failed_start_its_lead_is_told_not_to_wait(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        until("the lead is told", async || Ok(told(f, b.lead).await?.len() == 1)).await?;
        lead_writes(f, &b.token, "r-1:c-2", "Try again.").await?;
        until("the lead is told again", async || Ok(told(f, b.lead).await?.len() == 2)).await?;
        assert_eq!(
            told(f, b.lead).await?[1],
            "Helper researcher couldn't start: its environment didn't start, 2 times now. It hasn't read its brief. \
             Don't wait for it: do its part another way, or tell your person. A message to it tries once more."
        );
        Ok(())
    }))
    .await
}

/// As if `helper`'s workspace had been measured at `bytes`.
async fn sized(f: &Fixture, helper: &ConversationId, bytes: i64) -> TestResult {
    sqlx::query(
        "UPDATE workspaces SET size_bytes = $2 WHERE id = (SELECT workspace_id FROM conversations WHERE id = $1)",
    )
    .bind(Uuid::parse_str(helper.as_str())?)
    .bind(bytes)
    .execute(&f.pool)
    .await?;
    Ok(())
}

// TEST: GW-I-851
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_851_a_full_workspace_keeps_the_brief_back_and_never_the_person(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        until("the helper is failed", async || {
            Ok(state(f, &b.helper).await? == ("failed".to_owned(), true))
        })
        .await?;
        mended(f);
        // The failed start's clean-up measures the workspace: only what is set after it stays.
        f.until_released(&b.helper).await?;
        sized(f, &b.helper, i64::MAX).await?;
        let path = format!("/api/v1/conversations/{}/messages", b.helper);
        let sent = f
            .action(
                &path,
                &b.cookie,
                Some("p-1"),
                &json!({"text": "Make room, please."}),
            )
            .await?;
        assert_eq!(sent.status(), 202, "{}", sent.text().await?);
        until("its environment starts", async || {
            Ok(f.backend.created(&b.helper).is_some())
        })
        .await?;
        f.forget_runtime(&b.helper)?;
        let mut runtime = f.runtime_for(&b.helper).await?;
        assert_eq!(
            turn(&mut runtime).await?,
            ("Make room, please.".to_owned(), None)
        );
        runs(f, &b.helper).await?;
        // There is room again: its lead's next message brings the brief it never read.
        sized(f, &b.helper, 0).await?;
        lead_writes(f, &b.token, "r-1:c-2", "Round half up.").await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(brief.as_deref(), Some(OBJECTIVE), "{text}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-851
/// Given another brief since, it gets that one and never the old one later.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_851_a_helper_given_a_new_brief_never_gets_the_old_one(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        until("the helper is failed", async || {
            Ok(state(f, &b.helper).await? == ("failed".to_owned(), true))
        })
        .await?;
        mended(f);
        // The failed start's clean-up measures the workspace: only what is set after it stays.
        f.until_released(&b.helper).await?;
        // The person's words go alone, and the helper's run ends well.
        sized(f, &b.helper, i64::MAX).await?;
        let path = format!("/api/v1/conversations/{}/messages", b.helper);
        let sent = f
            .action(
                &path,
                &b.cookie,
                Some("p-1"),
                &json!({"text": "Make room, please."}),
            )
            .await?;
        assert_eq!(sent.status(), 202, "{}", sent.text().await?);
        until("its environment starts", async || {
            Ok(f.backend.created(&b.helper).is_some())
        })
        .await?;
        f.forget_runtime(&b.helper)?;
        let mut runtime = f.runtime_for(&b.helper).await?;
        assert_eq!(turn(&mut runtime).await?.1, None);
        runs(f, &b.helper).await?;
        sized(f, &b.helper, 0).await?;
        // Its lead starts it again, with another brief.
        let again = start(f, &b.token, "r-1:c-2", "Find the Q4 revenue by region.").await?;
        assert_eq!(
            again["member"]["conversation"],
            json!(b.helper.as_str()),
            "{again}"
        );
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(
            brief.as_deref(),
            Some("Find the Q4 revenue by region."),
            "{text}"
        );
        for (seq, event) in [
            (
                3,
                Event::RunStarted {
                    run_id: "m-2".parse()?,
                },
            ),
            (
                4,
                Event::RunCompleted {
                    run_id: "m-2".parse()?,
                },
            ),
        ] {
            let frame = ServerFrame::Event {
                seq: seq.into(),
                run_id: Some("m-2".parse()?),
                step: None,
                ts: "2026-01-01T00:00:02Z".into(),
                event,
            };
            f.gateway.events().append(&b.helper, frame).await?;
        }
        // What comes next is a message like any other: no brief, old or new.
        lead_writes(f, &b.token, "r-1:c-3", "Round half up.").await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(brief, None, "{text}");
        assert!(text.starts_with("New messages from your lead"), "{text}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-846
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_846_a_wake_dropped_with_a_failed_start_goes_again(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        mended(f);
        lead_writes(f, &b.token, "r-1:c-2", "Round half up.").await?;
        until("its environment starts", async || Ok(f.backend.created(&b.helper).is_some())).await?;
        f.forget_runtime(&b.helper)?;
        let mut runtime = f.runtime_for(&b.helper).await?;
        assert!(turn(&mut runtime).await?.1.is_some(), "the brief first");
        // Its run ends with its lead's message unread, its environment is stopped, and none can start.
        f.backend.fail_create.store(true, Ordering::SeqCst);
        runs(f, &b.helper).await?;
        let (_, admin) = f.login("admin@example.invalid").await?;
        let path = format!("/api/v1/admin/sandboxes/{}/stop", b.helper);
        let stopped = f.action(&path, &admin, Some("stop-1"), &json!({})).await?;
        assert!(stopped.status().is_success(), "{}", stopped.text().await?);
        drop(runtime);
        until("its wake is dropped with the start", async || {
            f.gateway.reconcile_agent_teams_now().await?;
            Ok(wakes(f, &b.helper).await? == ["failed"])
        })
        .await?;
        // No pass tries again at once; half a minute later one does.
        let tried = f.backend.creates.load(Ordering::SeqCst);
        for _ in 0..3 {
            f.gateway.reconcile_agent_teams_now().await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert_eq!(f.backend.creates.load(Ordering::SeqCst), tried, "not at every look");
        sqlx::query(
            "UPDATE idempotency SET updated_at = updated_at - interval '31 seconds' WHERE conversation_id = $1",
        )
        .bind(Uuid::parse_str(b.helper.as_str())?)
        .execute(&f.pool)
        .await?;
        f.gateway.reconcile_agent_teams_now().await?;
        until("half a minute later it is tried again", async || {
            Ok(f.backend.creates.load(Ordering::SeqCst) == tried + 1
                && wakes(f, &b.helper).await? == ["failed"])
        })
        .await?;
        // A new message doesn't wait for that.
        mended(f);
        lead_writes(f, &b.token, "r-1:c-3", "Are you there?").await?;
        until("the new message starts it", async || {
            f.gateway.reconcile_agent_teams_now().await?;
            Ok(f.backend.creates.load(Ordering::SeqCst) == tried + 2)
        })
        .await?;
        f.forget_runtime(&b.helper)?;
        let mut runtime = f.runtime_for(&b.helper).await?;
        let (text, _) = turn(&mut runtime).await?;
        assert!(text.starts_with("New messages from your lead since message"), "{text}");
        assert_eq!(wakes(f, &b.helper).await?.len(), 1, "one turn, however often it was tried");
        Ok(())
    }))
    .await
}

/// What became of `helper`'s wakes, oldest first.
async fn wakes(f: &Fixture, helper: &ConversationId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND key LIKE 'team-wake:%' ORDER BY ordinal",
    )
    .bind(Uuid::parse_str(helper.as_str())?)
    .fetch_all(&f.pool)
    .await?)
}

/// Turns are kept an hour, and the clean-up looks every second.
const KEPT_SHORTLY: &str =
    "[agent_teams]\nenabled = true\n[limits]\nidempotency_hours=1\nidempotency_purge_seconds=1\n";

/// A day goes by for `helper`'s turns, and the clean-up with it: a stranger's old turn, which it takes, says so.
async fn a_day_later(f: &Fixture, helper: &ConversationId) -> TestResult {
    sqlx::query(
        "UPDATE idempotency SET created_at = created_at - interval '30 hours' WHERE conversation_id = $1",
    )
    .bind(Uuid::parse_str(helper.as_str())?)
    .execute(&f.pool)
    .await?;
    for _ in 0..2 {
        sqlx::query(
            "INSERT INTO idempotency (key, user_id, route, response_status, response_body, created_at) \
             SELECT 'sweep-witness', id, 'witness', 202, '{}', CURRENT_TIMESTAMP - interval '30 hours' FROM users LIMIT 1",
        )
        .execute(&f.pool)
        .await?;
        until("the clean-up ran", async || {
            Ok(sqlx::query_scalar(
                "SELECT NOT EXISTS (SELECT 1 FROM idempotency WHERE key = 'sweep-witness')",
            )
            .fetch_one(&f.pool)
            .await?)
        })
        .await?;
    }
    Ok(())
}

/// `helper`'s environment starts after its lead wrote `text`: its runtime.
async fn starts_for(
    f: &Fixture,
    b: &Broken,
    (key, text): (&str, &str),
) -> Result<support::runtime::Runtime> {
    mended(f);
    lead_writes(f, &b.token, key, text).await?;
    until("its environment starts", async || {
        Ok(f.backend.created(&b.helper).is_some())
    })
    .await?;
    f.forget_runtime(&b.helper)?;
    f.runtime_for(&b.helper).await
}

// TEST: GW-I-863
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_863_a_day_after_the_failed_start_the_brief_still_comes_first_and_once(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        KEPT_SHORTLY,
        async |f| {
            let b = broken(f).await?;
            a_day_later(f, &b.helper).await?;
            let mut runtime = starts_for(f, &b, ("r-1:c-2", "Round half up.")).await?;
            let (text, brief) = turn(&mut runtime).await?;
            assert_eq!(brief.as_deref(), Some(OBJECTIVE), "the brief first: {text}");
            // Another day: what it read doesn't come again, though the try that failed is still known.
            runs(f, &b.helper).await?;
            a_day_later(f, &b.helper).await?;
            f.gateway.reconcile_agent_teams_now().await?;
            let (text, brief) = turn(&mut runtime).await?;
            assert_eq!(brief, None, "the brief once: {text}");
            assert!(text.starts_with("New messages from your lead"), "{text}");
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-864
/// An earlier release cleaned up the oldest of its tries: counted, the next one got the key of the second, and was never sent.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_864_a_try_never_gets_the_key_of_an_earlier_one(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        lead_writes(f, &b.token, "r-1:c-2", "Are you there?").await?;
        until("the next try failed too", async || {
            Ok(dropped(f, &b.helper).await? == 2)
        })
        .await?;
        let gone = sqlx::query("DELETE FROM idempotency WHERE key = 'team-start:' || $1")
            .bind(b.helper.as_str())
            .execute(&f.pool)
            .await?;
        assert_eq!(gone.rows_affected(), 1);
        let mut runtime = starts_for(f, &b, ("r-1:c-3", "Round half up.")).await?;
        let (text, brief) = turn(&mut runtime).await?;
        assert_eq!(brief.as_deref(), Some(OBJECTIVE), "the brief first: {text}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-866
/// An environment that runs ends the pause of a turn which had none. It changes nothing for one that its runtime can't read:
/// refused, it went again at every pass.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_866_a_wake_its_runtime_is_too_old_for_waits_for_its_next_try(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        let mut runtime = starts_for(f, &b, ("r-1:c-2", "Round half up.")).await?;
        assert!(turn(&mut runtime).await?.1.is_some(), "the brief first");
        runs(f, &b.helper).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        let (text, _) = turn(&mut runtime).await?;
        assert!(text.starts_with("New messages from your lead"), "{text}");
        for (error, goes) in [("runtime_too_old", false), ("sandbox_failed", true)] {
            let refused = sqlx::query(
                "UPDATE idempotency SET execution_status = 'failed', execution_error = $2, updated_at = CURRENT_TIMESTAMP \
                 WHERE conversation_id = $1 AND key LIKE 'team-wake:%'",
            )
            .bind(Uuid::parse_str(b.helper.as_str())?)
            .bind(error)
            .execute(&f.pool)
            .await?;
            assert_eq!(refused.rows_affected(), 1);
            f.gateway.reconcile_agent_teams_now().await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let now = wakes(f, &b.helper).await?;
            assert_eq!(now != ["failed"], goes, "{error}: {now:?}");
        }
        Ok(())
    }))
    .await
}

// TEST: GW-I-862
/// A wake that was given up is never tried by the clock, nor since an environment runs. Its key is the next message's too, so that
/// one wakes the helper.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_862_a_wake_given_up_goes_for_a_new_message_only(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let (b, _runtime) = given_up(f).await?;
        for _ in 0..3 {
            f.gateway.reconcile_agent_teams_now().await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert_eq!(wakes(f, &b.helper).await?, ["failed"], "by itself");
        assert_eq!(
            next_at(f, &b).await?,
            None,
            "and its page names no next try"
        );
        lead_writes(f, &b.token, "r-1:c-3", "Are you there?").await?;
        until("the new message takes it along", async || {
            f.gateway.reconcile_agent_teams_now().await?;
            Ok(wakes(f, &b.helper).await? != ["failed"])
        })
        .await?;
        let now = wakes(f, &b.helper).await?;
        assert_eq!(now.len(), 1, "one turn under one key: {now:?}");
        Ok(())
    }))
    .await
}

/// When the helper's page says that its turns are tried again.
async fn next_at(f: &Fixture, b: &Broken) -> Result<Option<String>> {
    let path = format!("/api/v1/conversations/{}/messages/queued", b.helper);
    let list: Value = f.get(&path, &b.cookie).await?.json().await?;
    Ok(list["starts_again"]["next_at"].as_str().map(str::to_owned))
}

// TEST: GW-I-859
/// Its decision engine was turned off, so each try is refused before any environment is asked for. A refused try counts as one:
/// neither the environment that still runs nor the message that came before it makes the next one due at once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_859_a_refused_wake_waits_for_its_next_try(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let b = broken(f).await?;
        let mut runtime = starts_for(f, &b, ("r-1:c-2", "Round half up.")).await?;
        assert!(turn(&mut runtime).await?.1.is_some(), "the brief first");
        runs(f, &b.helper).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        let (text, _) = turn(&mut runtime).await?;
        assert!(text.starts_with("New messages from your lead"), "{text}");
        let profile = json!({"name": "p", "display_name": "P", "skills": "all", "mcp_servers": [], "connectors": [],
            "rules": [], "limits": {}, "decision_engine": "gone"});
        sqlx::query("UPDATE conversations SET profile = $2, profile_id = $3, profile_version = 1 WHERE id = $1")
            .bind(Uuid::parse_str(b.helper.as_str())?)
            .bind(profile)
            .bind(Uuid::now_v7())
            .execute(&f.pool)
            .await?;
        // Dropped before its lead wrote, so that message is newer than the failure.
        sqlx::query(
            "UPDATE idempotency SET execution_status = 'failed', execution_error = 'sandbox_failed', \
             updated_at = CURRENT_TIMESTAMP - interval '1 hour' WHERE conversation_id = $1 AND key LIKE 'team-wake:%'",
        )
        .bind(Uuid::parse_str(b.helper.as_str())?)
        .execute(&f.pool)
        .await?;
        let due = next_at(f, &b).await?.ok_or("none")?;
        f.gateway.reconcile_agent_teams_now().await?;
        let refused = next_at(f, &b).await?.ok_or("none")?;
        assert!(refused > due, "the refused try counts: {due}, then {refused}");
        for _ in 0..2 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            f.gateway.reconcile_agent_teams_now().await?;
        }
        assert_eq!(next_at(f, &b).await?, Some(refused), "no try at each pass");
        assert_eq!(wakes(f, &b.helper).await?, ["failed"]);
        Ok(())
    }))
    .await
}

/// A helper whose lead's message waits unread, and whose wake for it was given up.
async fn given_up(f: &Fixture) -> Result<(Broken, support::runtime::Runtime)> {
    let b = broken(f).await?;
    let mut runtime = starts_for(f, &b, ("r-1:c-2", "Round half up.")).await?;
    assert!(turn(&mut runtime).await?.1.is_some(), "the brief first");
    runs(f, &b.helper).await?;
    f.gateway.reconcile_agent_teams_now().await?;
    let (text, _) = turn(&mut runtime).await?;
    assert!(text.starts_with("New messages from your lead"), "{text}");
    sqlx::query(
        "UPDATE idempotency SET execution_status = 'failed', execution_error = 'sandbox_failed', \
         execution_cause = 'given_up', updated_at = CURRENT_TIMESTAMP WHERE conversation_id = $1 AND key LIKE 'team-wake:%'",
    )
    .bind(Uuid::parse_str(b.helper.as_str())?)
    .execute(&f.pool)
    .await?;
    Ok((b, runtime))
}

/// Whether a given-up wake goes after all, when a newer message came while `refused` held and then `allowed` did. The pause after
/// a refusal is half a minute of real time.
async fn goes_after(
    f: &Fixture,
    [refused, allowed]: [&'static str; 2],
    page: bool,
) -> Result<bool> {
    let (b, _runtime) = given_up(f).await?;
    let change = async |statement: &'static str| {
        let helper = Uuid::parse_str(b.helper.as_str())?;
        let changed = sqlx::query(statement).bind(helper).execute(&f.pool).await?;
        assert_eq!(changed.rows_affected(), 1, "{statement}");
        Result::<()>::Ok(())
    };
    lead_writes(f, &b.token, "r-1:c-3", "Are you there?").await?;
    change(refused).await?;
    for _ in 0..3 {
        f.gateway.reconcile_agent_teams_now().await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert_eq!(wakes(f, &b.helper).await?, ["failed"], "refused");
    if page {
        assert!(
            next_at(f, &b).await?.is_some(),
            "its page names the next try"
        );
    }
    change(allowed).await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    while wakes(f, &b.helper).await? == ["failed"] {
        if tokio::time::Instant::now() > deadline {
            return Ok(false);
        }
        f.gateway.reconcile_agent_teams_now().await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Ok(true)
}

// TEST: GW-I-868
/// Its workspace was full. Nothing newer came after that, so nobody ever tried again, with room enough.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_868_refused_for_a_new_message_it_goes_once_there_is_room(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let size = [
            "UPDATE workspaces SET size_bytes = 9223372036854775807 WHERE id = (SELECT workspace_id FROM conversations WHERE id = $1)",
            "UPDATE workspaces SET size_bytes = 0 WHERE id = (SELECT workspace_id FROM conversations WHERE id = $1)",
        ];
        assert!(goes_after(f, size, true).await?, "it sleeps on its messages");
        Ok(())
    }))
    .await
}

// TEST: GW-I-868
/// Its person was off meanwhile: nothing that came by then goes on by itself once they are back (GW-I-860).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_868_refused_as_its_person_is_off_it_rests(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let person = [
            "UPDATE users SET disabled_at = now() WHERE id = (SELECT owner_id FROM conversations WHERE id = $1)",
            "UPDATE users SET disabled_at = NULL WHERE id = (SELECT owner_id FROM conversations WHERE id = $1)",
        ];
        assert!(!goes_after(f, person, false).await?, "old by now");
        Ok(())
    }))
    .await
}

// TEST: GW-I-869
/// Cleaned up after a day, it was sent anew under the same key, for the same old messages.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_869_a_day_later_a_given_up_wake_still_rests(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        KEPT_SHORTLY,
        async |f| {
            let (b, _runtime) = given_up(f).await?;
            // The lead's own is kept too: it is in the team, and no member of it.
            let leads = sqlx::query(
                "INSERT INTO idempotency (key, user_id, route, response_status, response_body, conversation_id, execution_status, \
                 execution_error, execution_cause, created_at) SELECT 'team-wake:' || id || ':7', owner_id, 'r', 202, '{}', id, \
                 'failed', 'sandbox_failed', 'given_up', CURRENT_TIMESTAMP - interval '30 hours' FROM conversations WHERE id = $1",
            )
            .bind(b.lead)
            .execute(&f.pool)
            .await?;
            assert_eq!(leads.rows_affected(), 1);
            a_day_later(f, &b.helper).await?;
            for _ in 0..3 {
                f.gateway.reconcile_agent_teams_now().await?;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            assert_eq!(wakes(f, &b.helper).await?, ["failed"], "the same old messages");
            let kept = || {
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key LIKE 'team-wake:%:7'",
                )
                .bind(b.lead)
                .fetch_one(&f.pool)
            };
            assert_eq!(kept().await?, 1, "the lead's");
            // Once the team is over nobody is woken, and they go.
            sqlx::query("UPDATE agent_teams SET state = 'ended', ended_at = CURRENT_TIMESTAMP WHERE lead_conversation = $1")
                .bind(b.lead)
                .execute(&f.pool)
                .await?;
            a_day_later(f, &b.helper).await?;
            assert_eq!((wakes(f, &b.helper).await?.len(), kept().await?), (0, 0));
            Ok(())
        },
    ))
    .await
}
