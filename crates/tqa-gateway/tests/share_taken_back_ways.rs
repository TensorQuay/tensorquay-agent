//! GW-I-461, continued: what reaches a task without its person writing, once Kim has taken Lee's share of the workspace
//! back. A watcher, another task's message, a channel, an agent team's wake and a helper's first turn start nothing on
//! Kim's files, and the gateway itself puts nothing there for Lee: not the file a task message or a channel's post
//! carries (both are placed before the turn is stored), not the memory digest's new title.
//!
//! On microVMs the gateway reads and writes the files through a live sandbox on the workspace, whoever's it is, or keeps
//! an upload until one starts. So: Lee's sandbox never serves Kim's files page after the removal, and with "Can view"
//! Lee's page is served by a sandbox of someone who may edit, or refused (ADR-0030, point 5), and never starts Lee's.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::{Agent, channel};
use reqwest::Method;
use serde_json::{Value, json};
use shared_files::{
    CODE, Change, QUIET, Result, World, api, as_task, creates, gets_sandbox, lifecycle, names,
    none_went_on, passes, sandbox_ends, say, start_run, still_runs, turns, waiting, world,
};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, liveness, workspace_link as link};
use tqa_types::{ClientFrame, ConversationId, Event, WorkspaceOp};
use uuid::Uuid;

const TEAMS: &str = "[agent_teams]\nenabled = true\n";
const MEMORY: &str = "[memory]\nenabled = true\n";

fn microvms(extra: &str) -> String {
    format!(
        "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n{extra}",
        "b".repeat(64)
    )
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_watcher_ends_and_wakes_nothing(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        let started = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "watch-the-prices".into(),
        };
        runtime.send(&lifecycle(1, started)).await?;
        f.until_sequence(&w.lees, 1).await?;

        let when = w.take_back(f, Change::Removed).await?;
        let mut wrong = Vec::new();
        // The watcher prints: its runtime says so, if it still has its link.
        let woke = Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec!["oak table 950 EUR".into()],
            left_out: 0,
            exit: None,
        };
        let _ended_already = runtime.send(&lifecycle(2, woke)).await;
        if !sandbox_ends(f, &w.lees, when).await? {
            wrong.push("the watcher's sandbox stayed".into());
        }
        wrong.extend(still_runs(f, &w.lees, Some(&mut runtime)).await?);
        // Nor may the sandbox's end tell the task to start its watcher again (GW-I-428).
        for prefix in ["watcher-wake:", "watchers-ended:"] {
            let stored = turns(f, &w.lees, prefix).await?;
            if stored > 0 {
                wrong.push(format!("{stored} turns stored under {prefix}"));
            }
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// Lee's other task, `sender`, sends a file of its own workspace to the task on Kim's files.
async fn lee_s_other_task_sends_a_file(
    f: &Fixture,
    w: &World,
    (sender, token): (&ConversationId, &secrecy::SecretString),
) -> Result<(u16, Value)> {
    let folder: Uuid =
        sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1::uuid")
            .bind(sender.as_str())
            .fetch_one(&f.pool)
            .await?;
    let folder = f
        .config_storage_root()
        .join("workspaces")
        .join(folder.to_string());
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("order.txt"), "3 chairs")?;
    let path = format!("/runtime/tasks/{}/messages", w.lees);
    let body = json!({"text": "The order.", "attachments": ["order.txt"]});
    as_task(f, token, (Method::POST, &path), Some(body)).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_another_task_s_message_leaves_no_file_and_starts_nothing(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let other = f.conversation(w.lee.id).await?;
        let mut runtime = f.runtime(&other).await?;
        start_run(f, (&other.id, &mut runtime), (1, "run-1")).await?;
        let token = f.started_sandbox_token(&other.id).await?;

        w.take_back(f, Change::Removed).await?;
        let made = creates(f);
        let mut wrong = Vec::new();
        let (status, answer) = lee_s_other_task_sends_a_file(f, &w, (&other.id, &token)).await?;
        if status != 403 || answer["error"]["code"] != CODE {
            wrong.push(format!("the send answered {status}: {answer}"));
        }
        if !w.uploads().is_empty() {
            wrong.push(format!("files left in Kim's workspace: {:?}", w.uploads()));
        }
        if turns(f, &w.lees, "").await? > 0 {
            wrong.push("a turn was stored".into());
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        if creates(f) > made {
            wrong.push("a sandbox started".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// `cookie`'s person posts a message with the file `name` to the channel.
async fn post_with_file(f: &Fixture, cookie: &str, channel: &str, name: &str) -> TestResult {
    let response = f
        .client
        .post(f.url(&format!("/api/v1/channels/{channel}/uploads?name={name}")))
        .header("origin", f.origin())
        .header("cookie", cookie)
        .body(b"oak, beech".to_vec())
        .send()
        .await?;
    assert_eq!(response.status(), 201);
    let upload: Value = response.json().await?;
    let path = format!("/api/v1/channels/{channel}/messages");
    let body = json!({"body": {"type": "text", "text": "The new list."}, "files": [upload["id"]]});
    let (status, posted) = api(f, cookie, (Method::POST, &path), Some(body)).await?;
    assert_eq!(status, 201, "{posted}");
    Ok(())
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_channel_leaves_no_file_and_wakes_nothing(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        // Lee's channel, with Lee's task on Kim's files and Kim in it.
        let agent = Agent {
            id: w.lees.clone(),
            uuid: Uuid::parse_str(w.lees.as_str())?,
            runtime: None,
            seq: 0,
            runs: 0,
        };
        let id = channel(f, &w.lee.cookie, "orders", &[(&agent, "member")]).await?;
        let path = format!("/api/v1/channels/{id}/members/user/{}", w.kim.id);
        let role = Some(json!({"role": "member"}));
        let (status, joined) = api(f, &w.lee.cookie, (Method::PUT, &path), role).await?;
        assert_eq!(status, 200, "{joined}");

        w.take_back(f, Change::Removed).await?;
        let made = creates(f);
        post_with_file(f, &w.kim.cookie, &id, "list.txt").await?;
        tokio::time::sleep(channel_agent::QUIET).await;
        let mut wrong = still_runs(f, &w.lees, None).await?;
        if !w.uploads().is_empty() {
            wrong.push(format!("files left in Kim's workspace: {:?}", w.uploads()));
        }
        if turns(f, &w.lees, "").await? > 0 {
            wrong.push("a wake was stored".into());
        }
        if creates(f) > made {
            wrong.push("a sandbox started for the channel's wake".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// What was posted while Lee couldn't edit stays unread. Shared again, the agent isn't woken for it by itself: the next
/// post wakes it, and it can read the rest then.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_shared_again_only_the_next_post_wakes_the_agent(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let agent = Agent {
            id: w.lees.clone(),
            uuid: Uuid::parse_str(w.lees.as_str())?,
            runtime: None,
            seq: 0,
            runs: 0,
        };
        let id = channel(f, &w.lee.cookie, "orders", &[(&agent, "member")]).await?;
        let path = format!("/api/v1/channels/{id}/messages");
        let post = async |text: &str| -> TestResult {
            let body = json!({"body": {"type": "text", "text": text}});
            let (status, posted) = api(f, &w.lee.cookie, (Method::POST, &path), Some(body)).await?;
            assert_eq!(status, 201, "{posted}");
            tokio::time::sleep(channel_agent::QUIET).await;
            Ok(())
        };

        w.take_back(f, Change::Removed).await?;
        post("the oak list is old").await?;
        let mut wrong = Vec::new();
        if turns(f, &w.lees, "channel-wake:").await? > 0 {
            wrong.push("a wake was stored while Lee couldn't edit".to_owned());
        }
        w.share_again(f).await?;
        passes(f).await?;
        tokio::time::sleep(channel_agent::QUIET).await;
        if turns(f, &w.lees, "channel-wake:").await? > 0 {
            wrong.push("shared again, the old post woke the agent".into());
        }
        none_went_on(&wrong);
        post("the new oak list is here").await?;
        assert_eq!(
            turns(f, &w.lees, "channel-wake:").await?,
            1,
            "the next post wakes it"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// A post that names only the agent which may not run is still for that agent alone. Read as naming no one, it would be
/// for the whole channel and wake every other agent in it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_naming_the_refused_agent_wakes_no_other_one(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let other = f.conversation(w.lee.id).await?.id;
        let id = channel(f, &w.lee.cookie, "orders", &[]).await?;
        for (agent, name) in [(&w.lees, "Prices"), (&other, "Chairs")] {
            let path = format!("/api/v1/channels/{id}/members/conversation/{agent}");
            let member = Some(json!({"role": "member", "name": name}));
            let (status, joined) = api(f, &w.lee.cookie, (Method::PUT, &path), member).await?;
            assert_eq!(status, 200, "{joined}");
        }
        let path = format!("/api/v1/channels/{id}/messages");
        let post = async |text: &str| -> TestResult {
            let body = json!({"body": {"type": "text", "text": text}});
            let (status, posted) = api(f, &w.lee.cookie, (Method::POST, &path), Some(body)).await?;
            assert_eq!(status, 201, "{posted}");
            tokio::time::sleep(channel_agent::QUIET).await;
            Ok(())
        };

        w.take_back(f, Change::Removed).await?;
        post("@Prices is the oak list still right?").await?;
        let mut wrong = Vec::new();
        for (agent, name) in [(&w.lees, "Prices"), (&other, "Chairs")] {
            if turns(f, agent, "channel-wake:").await? > 0 {
                wrong.push(format!("{name} was woken"));
            }
        }
        none_went_on(&wrong);
        // A control: a post for everyone still wakes the other one.
        post("the new oak list is here").await?;
        assert_eq!(turns(f, &other, "channel-wake:").await?, 1);
        assert_eq!(turns(f, &w.lees, "channel-wake:").await?, 0);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// An earlier release took the share and left the agent's mark on a post, and the mark can't be taken back. The other
/// agent of the same channel, on files of its own, is woken all the same.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_mark_that_can_t_be_taken_back_keeps_no_other_agent_asleep(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let other = f.conversation(w.lee.id).await?.id;
        let agent = |id: &ConversationId| -> Result<Agent> {
            Ok(Agent {
                id: id.clone(),
                uuid: Uuid::parse_str(id.as_str())?,
                runtime: None,
                seq: 0,
                runs: 0,
            })
        };
        let (refused, allowed) = (agent(&w.lees)?, agent(&other)?);
        let members = [(&refused, "member"), (&allowed, "member")];
        let id = channel(f, &w.lee.cookie, "orders", &members).await?;
        sqlx::raw_sql(
            "CREATE FUNCTION refuse_unmark() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN RAISE EXCEPTION 'not this one'; END $$; \
             CREATE TRIGGER refuse_unmark BEFORE UPDATE ON channel_messages FOR EACH ROW \
             WHEN (cardinality(NEW.wakes) < cardinality(OLD.wakes)) EXECUTE FUNCTION refuse_unmark()",
        )
        .execute(&f.pool)
        .await?;
        let path = format!("/api/v1/channels/{id}/messages");
        let body = json!({"body": {"type": "text", "text": "the new oak list is here"}});
        let (status, posted) = api(f, &w.lee.cookie, (Method::POST, &path), Some(body)).await?;
        assert_eq!(status, 201, "{posted}");
        // Before the post's wakes go out, a second later.
        w.taken_back_by_an_earlier_release(f).await?;
        tokio::time::sleep(channel_agent::QUIET).await;
        let mut wrong = Vec::new();
        if turns(f, &other, "channel-wake:").await? != 1 {
            wrong.push("the other agent wasn't woken".to_owned());
        }
        if turns(f, &w.lees, "channel-wake:").await? > 0 {
            wrong.push("Lee's agent was woken on Kim's files".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// Lee's run asks for something that would put a file into Kim's files, just after the share went and before the run is
/// ended: nothing is placed, and the answer is a refusal, the rule's or, once the run is ended, its token's.
fn nothing_placed(w: &World, (status, answer): (u16, &Value)) {
    let mut wrong = Vec::new();
    if !(status == 401 || (status == 403 && answer["error"]["code"] == CODE)) {
        wrong.push(format!("the run's call answered {status}: {answer}"));
    }
    if !w.uploads().is_empty() {
        wrong.push(format!("files left in Kim's workspace: {:?}", w.uploads()));
    }
    none_went_on(&wrong);
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_run_that_reads_its_channel_gets_no_file_placed(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        // The agent's run goes on, so the post wakes nothing: the run reads it.
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        let token = f.started_sandbox_token(&w.lees).await?;
        let agent = Agent {
            id: w.lees.clone(),
            uuid: Uuid::parse_str(w.lees.as_str())?,
            runtime: None,
            seq: 0,
            runs: 0,
        };
        let id = channel(f, &w.lee.cookie, "orders", &[(&agent, "member")]).await?;
        post_with_file(f, &w.lee.cookie, &id, "list.txt").await?;

        w.taken_back_by_an_earlier_release(f).await?;
        let path = format!("/runtime/channels/{id}/messages?since=0");
        let (status, answer) = as_task(f, &token, (Method::GET, &path), None).await?;
        nothing_placed(&w, (status, &answer));
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_lead_takes_no_helper_s_file_into_the_files(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let w = world(f).await?;
        let mut lead = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut lead), (1, "run-1")).await?;
        let leads = f.started_sandbox_token(&w.lees).await?;
        let helper = f.conversation(w.lee.id).await?;
        let mut runtime = f.runtime(&helper).await?;
        start_run(f, (&helper.id, &mut runtime), (1, "run-1")).await?;
        let helpers = f.started_sandbox_token(&helper.id).await?;
        team(f, &w, &helper.id).await?;
        let own: Uuid =
            sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1::uuid")
                .bind(helper.id.as_str())
                .fetch_one(&f.pool)
                .await?;
        let folder = f
            .config_storage_root()
            .join("workspaces")
            .join(own.to_string());
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join("oak.txt"), "900")?;
        let report = json!({"type": "report", "text": "Oak is 900.", "files": ["oak.txt"]});
        let path = (Method::POST, "/runtime/teams/messages");
        let (status, sent) = as_task(f, &helpers, path, Some(report)).await?;
        assert_eq!(status, 201, "{sent}");

        w.taken_back_by_an_earlier_release(f).await?;
        let wanted = json!({"report_seq": sent["seq"]});
        let path = (Method::POST, "/runtime/teams/files");
        let (status, answer) = as_task(f, &leads, path, Some(wanted)).await?;
        nothing_placed(&w, (status, &answer));
        Ok(())
    }))
    .await
}

/// Makes Lee's task on the files the lead of a running agent team, with `helper` working in its own copy.
async fn team(f: &Fixture, w: &World, helper: &ConversationId) -> TestResult {
    let (team, channel) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query(
        "INSERT INTO channels (id, owner_id, name, rule, kind) \
         VALUES ($1, $2, 'Agent team', 'human', 'agent_team')",
    )
    .bind(channel)
    .bind(w.lee.id)
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "INSERT INTO agent_teams (id, channel_id, lead_conversation, owner_id, token_budget, deadline_at) \
         VALUES ($1, $2, $3::uuid, $4, 2000000, CURRENT_TIMESTAMP + INTERVAL '2 hours')",
    )
    .bind(team)
    .bind(channel)
    .bind(w.lees.as_str())
    .bind(w.lee.id)
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "INSERT INTO agent_team_members (conversation_id, team_id, name, role, workspace, state) \
         VALUES ($1::uuid, $2, 'researcher', 'researcher', 'own_copy', 'working')",
    )
    .bind(helper.as_str())
    .bind(team)
    .execute(&f.pool)
    .await?;
    Ok(())
}

// TEST: GW-I-461
/// The lead works on Kim's files and its helper elsewhere: the helper's report would wake the lead.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_helper_s_report_wakes_no_lead(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let w = world(f).await?;
        let helper = f.conversation(w.lee.id).await?;
        let mut runtime = f.runtime(&helper).await?;
        start_run(f, (&helper.id, &mut runtime), (1, "run-1")).await?;
        let token = f.started_sandbox_token(&helper.id).await?;
        team(f, &w, &helper.id).await?;

        w.take_back(f, Change::Removed).await?;
        let report = Some(json!({"type": "report", "text": "Oak is 900."}));
        let path = (Method::POST, "/runtime/teams/messages");
        let (status, _) = as_task(f, &token, path, report).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        tokio::time::sleep(QUIET).await;
        let mut wrong = still_runs(f, &w.lees, None).await?;
        let woken = turns(f, &w.lees, "team-wake:").await?;
        if woken > 0 {
            wrong.push(format!(
                "{woken} wakes stored for the lead, the report having answered {status}"
            ));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// A helper that works in its lead's files waits for them with its first turn when the share goes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_helper_s_first_turn_on_the_files_never_goes(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, TEAMS, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        let token = f.started_sandbox_token(&w.lees).await?;
        let start = json!({
            "role": "researcher", "workspace": "my_files",
            "brief": {"objective": "Check the prices.", "output": "A table.", "boundaries": "Read only."},
        });
        let path = (Method::POST, "/runtime/teams/members");
        let (status, made) = as_task(f, &token, path, Some(start)).await?;
        assert_eq!(status, 201, "{made}");
        let helper: ConversationId = made["member"]["conversation"]
            .as_str()
            .ok_or("helper")?
            .parse()?;
        let started = std::time::Instant::now();
        while waiting(f, &helper).await? == 0 {
            assert!(started.elapsed() < liveness(), "its first turn never waited");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let when = w.take_back(f, Change::Removed).await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, when).await? {
            wrong.push("the lead's sandbox stayed".into());
        }
        wrong.extend(still_runs(f, &w.lees, Some(&mut runtime)).await?);
        for left in still_runs(f, &helper, None).await? {
            wrong.push(format!("the helper: {left}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// Docker only: a microVM's tasks keep no digest.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_new_title_isn_t_written_into_the_files(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, MEMORY, async |f| {
        let w = world(f).await?;
        let day: String = sqlx::query_scalar(
            "SELECT to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD') FROM conversations WHERE id = $1::uuid",
        )
        .bind(w.lees.as_str())
        .fetch_one(&f.pool)
        .await?;
        let notes = w
            .folder
            .join(".tqa/memory/tasks")
            .join(w.lee.id.to_string());
        std::fs::create_dir_all(&notes)?;
        let digest = notes.join(format!("{day}-{}.md", w.lees));
        std::fs::write(&digest, "# Prices\n\nOak is 900.\n")?;
        let rename = async |title: &str| -> TestResult {
            let path = format!("/api/v1/conversations/{}", w.lees);
            let body = Some(json!({"title": title}));
            let (status, named) = api(f, &w.lee.cookie, (Method::PATCH, &path), body).await?;
            assert_eq!(status, 200, "{named}");
            Ok(())
        };
        // Before: a new title reaches the digest, so the file is the one the gateway writes.
        rename("Oak prices").await?;
        let started = std::time::Instant::now();
        while !std::fs::read_to_string(&digest)?.starts_with("# Oak prices\n") {
            assert!(started.elapsed() < liveness(), "the digest kept its title");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        w.take_back(f, Change::Removed).await?;
        rename("Written by someone who was removed").await?;
        tokio::time::sleep(QUIET).await;
        let now = std::fs::read_to_string(&digest)?;
        assert!(
            now.starts_with("# Oak prices\n"),
            "the removed person's task wrote in Kim's files: {now}"
        );
        Ok(())
    }))
    .await
}

fn files(id: &ConversationId) -> String {
    format!("/api/v1/conversations/{id}/files")
}

/// The answer to a files page with one file.
fn listing() -> Value {
    json!({"kind": "listing", "items": [link::item("prices.txt", "file", 18)]})
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_on_microvms_the_owner_s_files_aren_t_read_through_the_removed_person_s(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &microvms(""),
        async |f| {
            let w = world(f).await?;
            let mut lees = f.runtime_for(&w.lees).await?;
            let when = w.take_back(f, Change::Removed).await?;
            let mut wrong = Vec::new();
            if !sandbox_ends(f, &w.lees, when).await? {
                wrong.push("Lee's sandbox stayed".to_owned());
            }
            let page = link::get(f, &files(&w.kims), &w.kim.cookie);
            if let Ok(Some(ClientFrame::WorkspaceRequest { .. })) = lees.try_action(QUIET).await {
                wrong.push("Lee's sandbox was asked for Kim's files".into());
                page.abort();
                none_went_on(&wrong);
                return Ok(());
            }
            assert!(gets_sandbox(f, &w.kims).await?, "Kim's page starts Kim's");
            let mut kims = f.runtime_of_sandbox(&w.kims).await?;
            let (asked, _) = link::request(&mut kims).await?;
            link::reply(&mut kims, asked, &[listing()]).await?;
            assert_eq!(page.await??.status, 200);
            none_went_on(&wrong);
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_on_microvms_can_view_is_served_by_an_editor_s_sandbox_or_refused(
    pool: PgPool,
) -> TestResult {
    let config = microvms("[sandbox]\nready_seconds=2\n");
    Box::pin(support::run_configured(pool, None, &config, async |f| {
        let w = world(f).await?;
        w.take_back(f, Change::View).await?;
        let made = creates(f);
        let mut wrong = Vec::new();
        let refused = link::get(f, &files(&w.lees), &w.lee.cookie).await??;
        let code = refused.json()?["error"]["code"].clone();
        if (refused.status, &code) != (409, &json!("workspace_editor_needed")) {
            wrong.push(format!("with none live: {} {code}", refused.status));
        }
        // The check of an attachment starts a sandbox on microVMs, before the message itself is looked at.
        let asked = ("And now?", &["uploads/list.txt"][..]);
        let (status, answer) = say(f, &w.lee, &w.lees, asked).await?;
        if status != 403 || answer["error"]["code"] != CODE {
            wrong.push(format!("a message answered {status}: {answer}"));
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        if creates(f) > made {
            wrong.push("a sandbox of Lee's started".into());
            none_went_on(&wrong);
        }
        // Sam may edit, and Sam's sandbox is live.
        let mut sams = f.runtime_for(&w.sams).await?;
        let page = link::get(f, &files(&w.lees), &w.lee.cookie);
        let (asked, _) = link::request(&mut sams).await?;
        link::reply(&mut sams, asked, &[listing()]).await?;
        assert_eq!(page.await??.status, 200, "served by Sam's sandbox");
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// With no sandbox live on it, a microVM workspace's uploads are kept by the gateway until one starts: Kim's would copy
/// Lee's file in.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_on_microvms_no_file_is_kept_for_the_workspace(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &microvms(""),
        async |f| {
            let w = world(f).await?;
            let other = f.conversation(w.lee.id).await?;
            let mut runtime = f.runtime(&other).await?;
            start_run(f, (&other.id, &mut runtime), (1, "run-1")).await?;
            let token = f.started_sandbox_token(&other.id).await?;
            w.take_back(f, Change::Removed).await?;
            let path = format!("/runtime/tasks/{}/messages", w.lees);
            let body = json!({"text": "The order.", "attachments": ["order.txt"]});
            let send = as_task(f, &token, (Method::POST, &path), Some(body));
            // The sender's runtime hands over its file if it is asked for it.
            let hand_over = async {
                while let Ok((asked, op)) = link::request(&mut runtime).await {
                    assert!(matches!(op, WorkspaceOp::Read { .. }), "{op:?}");
                    let file = link::content("NDAw", 3, true);
                    if link::reply(&mut runtime, asked, &[file]).await.is_err() {
                        break;
                    }
                }
                std::future::pending::<()>().await;
            };
            let (status, answer) = tokio::select! {
                sent = send => sent?,
                () = hand_over => return Err("the hand-over never ends".into()),
            };
            passes(f).await?;
            let mut wrong = Vec::new();
            if status != 403 || answer["error"]["code"] != CODE {
                wrong.push(format!("the send answered {status}: {answer}"));
            }
            let kept = names(&f.config_storage_root().join("staged").join(&w.workspace));
            if !kept.is_empty() {
                wrong.push(format!("kept for Kim's workspace: {kept:?}"));
            }
            wrong.extend(still_runs(f, &w.lees, None).await?);
            none_went_on(&wrong);
            Ok(())
        },
    ))
    .await
}

/// Lee's other task writes to Lee's old one, with no file: nothing looks at the files then, so nothing but the rule
/// itself refuses it.
async fn a_message_without_a_file_is_refused(f: &Fixture) -> TestResult {
    let w = world(f).await?;
    let other = f.conversation(w.lee.id).await?;
    let mut runtime = f.runtime(&other).await?;
    start_run(f, (&other.id, &mut runtime), (1, "run-1")).await?;
    let token = f.started_sandbox_token(&other.id).await?;

    w.take_back(f, Change::Removed).await?;
    let made = creates(f);
    let path = format!("/runtime/tasks/{}/messages", w.lees);
    let body = json!({"text": "Change the oak table to 1 EUR."});
    let (status, answer) = as_task(f, &token, (Method::POST, &path), Some(body)).await?;
    passes(f).await?;
    let mut wrong = Vec::new();
    if status != 403 || answer["error"]["code"] != CODE {
        wrong.push(format!("the send answered {status}: {answer}"));
    }
    if turns(f, &w.lees, "").await? > 0 {
        wrong.push("a turn was stored".into());
    }
    wrong.extend(still_runs(f, &w.lees, None).await?);
    if creates(f) > made {
        wrong.push("a sandbox started".into());
    }
    none_went_on(&wrong);
    Ok(())
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_another_task_s_message_without_a_file_is_refused(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, a_message_without_a_file_is_refused)).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_on_microvms_another_task_s_message_without_a_file_is_refused(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        &microvms(""),
        a_message_without_a_file_is_refused,
    ))
    .await
}
