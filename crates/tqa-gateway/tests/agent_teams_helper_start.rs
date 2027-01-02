//! A helper that has done nothing yet (found on 1 Jan 2027: its page said "Ready. Send a message to begin" while its files were being
//! copied, and also after that had failed).
//! - GW-I-872: its person's page is told what became of it, until its task has a history.
//! - GW-I-873: a person's message to one whose brief is due goes after the brief.
//! - GW-I-874: while its files are copied a message is refused, and after the copy failed.
//! - GW-I-875: so it is for one whose brief never reached it: it would work without one.
//! - GW-I-880: stopped before its brief was sent, it gets nothing any more, whatever becomes ready later.
//! - GW-I-879: brought back after its environment hadn't started, it is told of by what happened in its new round.
#[path = "support/fixture.rs"]
mod support;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult};
use tqa_types::{ConversationId, Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const ENABLED: &str = "[agent_teams]\nenabled = true\n";

/// A person's task that leads, in its run.
struct Lead {
    task: Uuid,
    token: String,
    cookie: String,
    /// Held: its link keeps the lead's environment.
    _runtime: support::runtime::Runtime,
}

async fn lead(f: &Fixture) -> Result<Lead> {
    f.admin().await?;
    let (person, cookie) = f.member("owner@example.invalid").await?;
    let conversation = f.conversation(person.id).await?;
    let runtime = f.runtime(&conversation).await?;
    f.gateway
        .events()
        .append(&conversation.id, support::started(1, "r-1")?)
        .await?;
    let token = f.backend.token(&conversation.id).ok_or("token")?;
    Ok(Lead {
        task: Uuid::parse_str(conversation.id.as_str())?,
        token: token.expose_secret().to_owned(),
        cookie,
        _runtime: runtime,
    })
}

/// Starts a researcher on `workspace`, sent again under its key while the store is busy.
async fn start(f: &Fixture, lead: &Lead, workspace: &str) -> Result<ConversationId> {
    let started = start_in(f, lead, "r-1", json!({"workspace": workspace})).await?;
    let id = started["member"]["conversation"]
        .as_str()
        .ok_or("conversation")?;
    Ok(id.parse()?)
}

/// Starts it, or brings it back, in the lead's `run`, with what `more` adds to the call: the answer.
async fn start_in(f: &Fixture, lead: &Lead, run: &str, more: Value) -> Result<Value> {
    let mut asked = json!({
        "role": "researcher",
        "brief": {"objective": "Find the Q3 revenue by region.", "output": "A table.",
                  "boundaries": "Don't edit the reports."},
    });
    for (name, value) in more.as_object().ok_or("object")? {
        asked[name] = value.clone();
    }
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        let response = f
            .client
            .post(f.url("/runtime/teams/members"))
            .bearer_auth(&lead.token)
            .header("idempotency-key", format!("{run}:c-1"))
            .header("x-tqa-run-id", run)
            .json(&asked)
            .send()
            .await?;
        let status = response.status();
        let body: Value = response.json().await?;
        if status == 503 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        }
        assert_eq!(status, 201, "{body}");
        return Ok(body);
    }
}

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

/// What the helper's page is told of its start.
async fn told(f: &Fixture, lead: &Lead, helper: &ConversationId) -> Result<Option<String>> {
    let path = format!("/api/v1/conversations/{helper}");
    let task: Value = f.get(&path, &lead.cookie).await?.json().await?;
    assert_eq!(task["team"]["role"], "member", "{task}");
    Ok(task["team"]["start"].as_str().map(str::to_owned))
}

async fn state(f: &Fixture, helper: &ConversationId) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT state FROM agent_team_members WHERE conversation_id = $1")
            .bind(Uuid::parse_str(helper.as_str())?)
            .fetch_one(&f.pool)
            .await?,
    )
}

/// The helper as it is before its first turn is stored, in one step: in `state`, its files `files`, and nothing sent to it.
async fn before_its_turn(
    f: &Fixture,
    helper: &ConversationId,
    (state_now, files): (&str, &str),
) -> TestResult {
    until("its first turn was stored", async || {
        Ok(state(f, helper).await? != "starting")
    })
    .await?;
    let id = Uuid::parse_str(helper.as_str())?;
    let mut transaction = f.pool.begin().await?;
    sqlx::query("DELETE FROM idempotency WHERE conversation_id = $1")
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "UPDATE agent_team_members SET state = $2, failed_run = false WHERE conversation_id = $1",
    )
    .bind(id)
    .bind(state_now)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("UPDATE workspaces SET state = $2 WHERE id = (SELECT workspace_id FROM conversations WHERE id = $1)")
        .bind(id)
        .bind(files)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}

/// The person writes to the helper: the status and the code of a refusal.
async fn says(f: &Fixture, lead: &Lead, helper: &ConversationId) -> Result<(u16, Option<String>)> {
    let path = format!("/api/v1/conversations/{helper}/messages");
    let body = json!({"text": "How far are you?", "attachments": []});
    let answer = f.action(&path, &lead.cookie, Some("says-1"), &body).await?;
    let status = answer.status().as_u16();
    let body: Value = answer.json().await?;
    Ok((status, body["error"]["code"].as_str().map(str::to_owned)))
}

/// The helper's stored turns in their order: `brief`, or `person`.
async fn turns(f: &Fixture, helper: &ConversationId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT CASE WHEN starts_with(key, 'team-start:') THEN 'brief' ELSE 'person' END FROM idempotency \
         WHERE conversation_id = $1 ORDER BY ordinal",
    )
    .bind(Uuid::parse_str(helper.as_str())?)
    .fetch_all(&f.pool)
    .await?)
}

// TEST: GW-I-872
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_872_its_page_is_told_what_became_of_it_until_it_has_a_history(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        let helper = start(f, &lead, "own_copy").await?;
        before_its_turn(f, &helper, ("starting", "forking")).await?;
        assert_eq!(told(f, &lead, &helper).await?.as_deref(), Some("copying"));
        sqlx::query("UPDATE workspaces SET state = 'ready' WHERE id = (SELECT workspace_id FROM conversations WHERE id = $1)")
            .bind(Uuid::parse_str(helper.as_str())?)
            .execute(&f.pool)
            .await?;
        assert_eq!(told(f, &lead, &helper).await?.as_deref(), Some("starting"));
        until("its brief is sent", async || Ok(turns(f, &helper).await? == ["brief"])).await?;
        assert_eq!(told(f, &lead, &helper).await?.as_deref(), Some("starting"), "on its way");
        let read = ServerFrame::Event {
            seq: 1.into(),
            run_id: None,
            step: None,
            ts: "2026-01-01T00:00:00Z".into(),
            event: Event::MessageUser {
                text: "You are researcher.".into(),
                attachments: Vec::new(),
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: None,
            },
        };
        f.gateway.events().append(&helper, read).await?;
        assert_eq!(told(f, &lead, &helper).await?, None, "its transcript says the rest");
        Ok(())
    }))
    .await
}

/// The lead's files are too large for a copy from now on.
async fn too_large(f: &Fixture, lead: &Lead) -> TestResult {
    let workspace: Uuid = sqlx::query_scalar(
        "UPDATE workspaces SET quota_bytes = 1048576 \
         WHERE id = (SELECT workspace_id FROM conversations WHERE id = $1) RETURNING id",
    )
    .bind(lead.task)
    .fetch_one(&f.pool)
    .await?;
    let files = f
        .config_storage_root()
        .join("workspaces")
        .join(workspace.to_string());
    std::fs::create_dir_all(&files)?;
    std::fs::write(files.join("big.bin"), vec![0_u8; 2 * 1024 * 1024])?;
    Ok(())
}

// TEST: GW-I-872
/// The lead's files are over the quota of a copy, as on a folder with several working copies of one repository.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_872_a_copy_that_failed_says_why_and_takes_no_message(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        too_large(f, &lead).await?;
        let helper = start(f, &lead, "own_copy").await?;
        until("its copy fails it", async || {
            Ok(state(f, &helper).await? == "failed")
        })
        .await?;
        assert_eq!(
            told(f, &lead, &helper).await?.as_deref(),
            Some("copy_too_large")
        );
        // GW-I-874: refused in words, and nothing of it waits.
        assert_eq!(
            says(f, &lead, &helper).await?,
            (409, Some("workspace_copy_failed".to_owned()))
        );
        assert!(turns(f, &helper).await?.is_empty());
        Ok(())
    }))
    .await
}

// TEST: GW-I-873
/// Its brief is due and not stored yet: the message was the first thing that it read.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_873_a_persons_message_goes_after_the_brief_that_is_due(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        let helper = start(f, &lead, "own_copy").await?;
        before_its_turn(f, &helper, ("starting", "ready")).await?;
        assert_eq!(says(f, &lead, &helper).await?, (202, None));
        assert_eq!(turns(f, &helper).await?, ["brief", "person"]);
        Ok(())
    }))
    .await
}

// TEST: GW-I-874
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_874_while_its_files_are_copied_a_message_is_refused(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        let helper = start(f, &lead, "own_copy").await?;
        before_its_turn(f, &helper, ("starting", "forking")).await?;
        assert_eq!(
            says(f, &lead, &helper).await?,
            (409, Some("workspace_not_ready".to_owned()))
        );
        assert!(
            turns(f, &helper).await?.is_empty(),
            "nothing waits to go before its brief"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-875
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_875_one_whose_brief_never_reached_it_takes_no_message(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        let helper = start(f, &lead, "own_copy").await?;
        before_its_turn(f, &helper, ("failed", "ready")).await?;
        assert_eq!(told(f, &lead, &helper).await?.as_deref(), Some("no_brief"));
        assert_eq!(
            says(f, &lead, &helper).await?,
            (409, Some("helper_not_started".to_owned()))
        );
        assert!(
            turns(f, &helper).await?.is_empty(),
            "it would work without its brief"
        );
        Ok(())
    }))
    .await
}

/// An event of the lead's task, as its runtime reports it.
async fn leads(
    f: &Fixture,
    lead: &Lead,
    (seq, run): (u64, Option<&str>),
    event: Event,
) -> TestResult {
    let frame = ServerFrame::Event {
        seq: seq.into(),
        run_id: run.map(str::parse).transpose()?,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    };
    f.gateway
        .events()
        .append(&lead.task.to_string().parse()?, frame)
        .await?;
    Ok(())
}

// TEST: GW-I-875
/// It worked in an earlier round and couldn't join this one: its work is there to be asked about, so its person's message goes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_875_one_that_has_worked_before_still_takes_a_message(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        let helper = start(f, &lead, "own_copy").await?;
        // A run never begins before its brief is stored. Begun earlier here, it would end the wait in `before_its_turn`, and
        // the brief would be stored behind that.
        until("its brief was stored", async || {
            Ok(state(f, &helper).await? != "starting")
        })
        .await?;
        assert_eq!(turns(f, &helper).await?, ["brief"]);
        f.gateway
            .events()
            .append(&helper, support::started(1, "m-1")?)
            .await?;
        let ended = ServerFrame::Event {
            seq: 2.into(),
            run_id: Some("m-1".parse()?),
            step: None,
            ts: "2026-01-01T00:00:01Z".into(),
            event: Event::RunCompleted {
                run_id: "m-1".parse()?,
            },
        };
        f.gateway.events().append(&helper, ended).await?;
        before_its_turn(f, &helper, ("failed", "ready")).await?;
        assert_eq!(
            told(f, &lead, &helper).await?,
            None,
            "its transcript says the rest"
        );
        assert_eq!(says(f, &lead, &helper).await?, (202, None));
        assert_eq!(turns(f, &helper).await?, ["person"]);
        Ok(())
    }))
    .await
}

// TEST: GW-I-879
/// A whole round goes by: its environment doesn't start, its lead ends the team, its person asks for more, and the lead brings it
/// back with a fresh copy of files that are too large by now. What failed in the round before hid that: its page gave no reason, and
/// its person's message started it without the brief.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_879_brought_back_it_says_what_became_of_it_in_its_new_round(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        f.backend.fail_create.store(true, Ordering::SeqCst);
        let helper = start(f, &lead, "own_copy").await?;
        until("its environment doesn't start", async || Ok(state(f, &helper).await? == "failed")).await?;
        assert_eq!(told(f, &lead, &helper).await?, None, "a message would start it, with its brief first");
        let done = f
            .client
            .post(f.url("/runtime/teams/done"))
            .bearer_auth(&lead.token)
            .header("idempotency-key", "r-1:c-2")
            .header("x-tqa-run-id", "r-1")
            .json(&json!({"summary": "I did it myself."}))
            .send()
            .await?;
        assert!(done.status().is_success(), "{}", done.text().await?);
        until("the round is over", async || {
            Ok(sqlx::query_scalar::<_, String>("SELECT state FROM agent_teams WHERE lead_conversation = $1")
                .bind(lead.task)
                .fetch_one(&f.pool)
                .await?
                == "ended")
        })
        .await?;
        // Its person asks for more, which opens the next round.
        leads(f, &lead, (2, Some("r-1")), Event::RunCompleted { run_id: "r-1".parse()? }).await?;
        let more = Event::MessageUser {
            text: "And now by month, please.".into(),
            attachments: Vec::new(),
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
        };
        leads(f, &lead, (3, None), more).await?;
        leads(f, &lead, (4, Some("r-2")), Event::RunStarted { run_id: "r-2".parse()? }).await?;
        f.backend.fail_create.store(false, Ordering::SeqCst);
        too_large(f, &lead).await?;
        let fresh = json!({"workspace": "own_copy", "files": "fresh_copy"});
        let back = start_in(f, &lead, "r-2", fresh).await?;
        assert_eq!(
            (&back["brought_back"], &back["round"], &back["member"]["conversation"]),
            (&json!(true), &json!(2), &json!(helper.as_str())),
            "{back}"
        );
        // Its fresh copy fails, and it is on its old one again.
        until("its fresh copy fails it", async || {
            Ok(state(f, &helper).await? == "failed"
                && sqlx::query_scalar::<_, String>(
                    "SELECT w.state FROM workspaces w JOIN conversations c ON c.workspace_id = w.id WHERE c.id = $1",
                )
                .bind(Uuid::parse_str(helper.as_str())?)
                .fetch_one(&f.pool)
                .await?
                    == "ready")
        })
        .await?;
        assert_eq!(told(f, &lead, &helper).await?.as_deref(), Some("copy_too_large"));
        let before = turns(f, &helper).await?;
        assert_eq!(says(f, &lead, &helper).await?, (409, Some("helper_not_started".to_owned())));
        assert_eq!(turns(f, &helper).await?, before, "nothing of it waits");
        Ok(())
    }))
    .await
}

// TEST: GW-I-880
/// Its files are still being copied as its person stops the team. They are ready a moment later, and the next looks at helpers that
/// wait for their brief must leave it alone.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_880_stopped_before_its_brief_was_sent_it_gets_nothing_more(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, ENABLED, async |f| {
        let lead = lead(f).await?;
        let helper = start(f, &lead, "own_copy").await?;
        before_its_turn(f, &helper, ("starting", "forking")).await?;
        let path = format!("/api/v1/conversations/{}/team/stop", lead.task);
        let stopped = f.action(&path, &lead.cookie, Some("stop-1"), &json!({})).await?;
        assert!(stopped.status().is_success(), "{}", stopped.text().await?);
        until("it is stopped", async || Ok(state(f, &helper).await? == "stopped")).await?;
        sqlx::query("UPDATE workspaces SET state = 'ready' WHERE id = (SELECT workspace_id FROM conversations WHERE id = $1)")
            .bind(Uuid::parse_str(helper.as_str())?)
            .execute(&f.pool)
            .await?;
        // Longer than the members' sweep, which sends what is due every five seconds.
        for _ in 0..3 {
            f.gateway.reconcile_agent_teams_now().await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        assert!(turns(f, &helper).await?.is_empty(), "no brief after the stop");
        assert_eq!(state(f, &helper).await?, "stopped");
        assert_eq!(told(f, &lead, &helper).await?, None, "its page says that it was stopped");
        Ok(())
    }))
    .await
}
