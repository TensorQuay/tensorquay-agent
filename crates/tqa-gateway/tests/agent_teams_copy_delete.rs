//! A helper's own copy is deleted once nothing works in it; a person may start a task of their own on it, and then it
//! stays theirs. Each case holds that task's request after its task's row and before its commit (an uncommitted answer
//! under its key), and the copy's delete comes to wait for it:
//! - GW-I-539: the helper's task is deleted, and its copy with it (`conversations::service::remove`).
//! - GW-I-540: the helper is brought back with a fresh copy, and its old one goes (`teams::bring_back::delete_old_copy`).
#[path = "support/agent_team.rs"]
mod agent_team;
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;
use agent_team::*;
use reqwest::Method;
use same_instant::until_this_waits;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use support::{Fixture, TestResult};
use tqa_types::{Event, ServerFrame};
use uuid::Uuid;

const ANSWER: &str = "%INSERT INTO idempotency%";
/// A deleted helper's own copy, deleted with its task: whichever of its statements waits for the copy's row.
const HELPERS_COPY: [&str; 2] = [
    "%UPDATE workspaces w SET state='deleted'%",
    "%FROM workspaces w JOIN conversations c%FOR UPDATE OF w%",
];
/// The brought-back helper's old copy, deleted once the fresh one is made: whichever of its statements waits for its
/// row.
const OLD_COPY: [&str; 2] = [
    "%UPDATE workspaces SET state = 'deleted'%NOT EXISTS (SELECT 1 FROM conversations WHERE workspace_id = $1 AND state = 'active')%",
    "SELECT id FROM workspaces WHERE id = $1 FOR UPDATE",
];

/// Waits until a statement like one of `patterns` waits for a lock.
async fn until_one_waits(side: &PgPool, patterns: &[&str]) -> Result<()> {
    let started = std::time::Instant::now();
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock' AND query LIKE ANY ($1))",
    )
    .bind(patterns)
    .fetch_one(side)
    .await?
    {
        if started.elapsed() > std::time::Duration::from_secs(30) {
            return Err(
                format!("no statement like one of {patterns:?} came to wait for a lock").into(),
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    Ok(())
}

async fn workspace_of(f: &Fixture, task: &tqa_types::ConversationId) -> Result<Uuid> {
    Ok(
        sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1::uuid")
            .bind(task.as_str())
            .fetch_one(&f.pool)
            .await?,
    )
}

async fn owner_of(f: &Fixture, task: &tqa_types::ConversationId) -> Result<Uuid> {
    Ok(
        sqlx::query_scalar("SELECT owner_id FROM conversations WHERE id = $1::uuid")
            .bind(task.as_str())
            .fetch_one(&f.pool)
            .await?,
    )
}

async fn state_of(f: &Fixture, workspace: Uuid) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT state FROM workspaces WHERE id = $1")
            .bind(workspace)
            .fetch_one(&f.pool)
            .await?,
    )
}

/// Active tasks on the copy other than `besides`.
async fn others_on(
    f: &Fixture,
    workspace: Uuid,
    besides: &tqa_types::ConversationId,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM conversations WHERE workspace_id = $1 AND state = 'active' AND id <> $2::uuid",
    )
    .bind(workspace)
    .bind(besides.as_str())
    .fetch_one(&f.pool)
    .await?)
}

/// A pool of the test's own, beside the gateway's: the hold and the looks at what waits must not take the connections
/// the requests and the gateway's sweeps wait in.
async fn side_pool(f: &Fixture) -> Result<PgPool> {
    Ok(sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*f.pool.connect_options()).clone())
        .await?)
}

/// The person's task request under `key` is held at its answer: an uncommitted answer under the same key.
async fn hold_answer(
    side: &PgPool,
    owner: Uuid,
    key: &str,
) -> Result<Transaction<'static, Postgres>> {
    let mut held = side.begin().await?;
    sqlx::query(
        "INSERT INTO idempotency (key, user_id, route, response_status, response_body) VALUES ($1, $2, 'held', 200, '{}')",
    )
    .bind(key)
    .bind(owner)
    .execute(&mut *held)
    .await?;
    Ok(held)
}

/// The person's own task on the copy.
async fn task_on(f: &Fixture, cookie: &str, workspace: Uuid, key: &str) -> Result<(u16, Value)> {
    let body = json!({"title": "My own look", "model_route": "local", "workspace_id": workspace});
    support::call(
        f,
        Method::POST,
        "/api/v1/conversations",
        cookie,
        (Some(body), Some(key)),
    )
    .await
}

// TEST: GW-I-539
/// The helper's task is deleted while the person's own task on its copy is being made: once that task commits, the copy
/// is that task's person's, and stays.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_539_a_helpers_copy_with_a_task_being_made_on_it_stays_when_the_helper_is_deleted(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        let copy = workspace_of(f, &t.researcher.0).await?;
        sqlx::query("UPDATE workspaces SET kind = 'helper_copy' WHERE id = $1")
            .bind(copy)
            .execute(&f.pool)
            .await?;
        sqlx::query("UPDATE agent_team_members SET state = 'done' WHERE team_id = $1 AND name = 'researcher'")
            .bind(t.id)
            .execute(&f.pool)
            .await?;
        let key = "gw-i-539-my-own-look";
        let side = side_pool(f).await?;
        let held = hold_answer(&side, owner_of(f, &t.lead.0).await?, key).await?;
        let path = format!("/api/v1/conversations/{}", t.researcher.0);
        let deleted = async {
            until_this_waits(&side, ANSWER).await?;
            support::call(f, Method::DELETE, &path, &t.cookie, (None::<Value>, None)).await
        };
        let release = async {
            until_one_waits(&side, &HELPERS_COPY).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (created, deleted, release) = tokio::join!(task_on(f, &t.cookie, copy, key), deleted, release);
        release?;
        let (created, deleted) = (created?, deleted?);
        assert_eq!(created.0, 201, "the task: {}", created.1);
        assert_eq!(deleted.0, 204, "the helper's delete: {}", deleted.1);
        assert_eq!(others_on(f, copy, &t.researcher.0).await?, 1);
        assert_eq!(state_of(f, copy).await?, "ready", "the copy went with a task on it");
        Ok(())
    })
    .await
}

/// Round 1 ends with `researcher` done, and a person's follow-up starts the lead's next run, `r-5`.
async fn between_rounds(f: &Fixture, t: &Team) -> Result<()> {
    sqlx::query(
        "UPDATE agent_team_members SET state = 'done' WHERE team_id = $1 AND name = 'researcher'",
    )
    .bind(t.id)
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "UPDATE agent_teams SET state = 'ended', stop_reason = 'done', \
         ended_at = CURRENT_TIMESTAMP - make_interval(secs => 5) WHERE id = $1",
    )
    .bind(t.id)
    .execute(&f.pool)
    .await?;
    let message = ServerFrame::Event {
        seq: 2.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event: Event::MessageUser {
            text: "Another pass, please.".into(),
            attachments: Vec::new(),
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
        },
    };
    f.gateway.events().append(&t.lead.0, message).await?;
    f.gateway
        .events()
        .append(&t.lead.0, support::started(3, "r-5")?)
        .await?;
    RUNS.lock()
        .map_err(|_| "runs")?
        .insert(t.lead.1.clone(), "r-5".to_owned());
    Ok(())
}

// TEST: GW-I-540
/// The helper is brought back with a fresh copy while the person's own task on its old copy is being made: the old copy
/// is that task's now, and stays.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_540_an_old_copy_with_a_task_being_made_on_it_stays_when_the_helper_gets_a_fresh_one(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        between_rounds(f, &t).await?;
        let old = workspace_of(f, &t.researcher.0).await?;
        let key = "gw-i-540-my-own-look";
        let side = side_pool(f).await?;
        let held = hold_answer(&side, owner_of(f, &t.lead.0).await?, key).await?;
        let brought = async {
            until_this_waits(&side, ANSWER).await?;
            let request = f
                .client
                .post(f.url("/runtime/teams/members"))
                .bearer_auth(&t.lead.1)
                .header("idempotency-key", "r-5:c-1")
                .header("x-tqa-run-id", "r-5")
                .json(&json!({
                    "role": "researcher", "workspace": "own_copy", "files": "fresh_copy",
                    "brief": {"objective": "Check round two's totals.", "output": "A table.", "boundaries": "Read only."},
                }));
            support::send_retrying(request).await
        };
        let release = async {
            until_one_waits(&side, &OLD_COPY).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (created, brought, release) = tokio::join!(task_on(f, &t.cookie, old, key), brought, release);
        release?;
        let (created, brought) = (created?, brought?);
        assert_eq!(created.0, 201, "the task: {}", created.1);
        assert_eq!(brought.0, 201, "the bring-back: {}", brought.1);
        assert_ne!(workspace_of(f, &t.researcher.0).await?, old, "a fresh copy");
        assert_eq!(others_on(f, old, &t.researcher.0).await?, 1);
        assert_eq!(state_of(f, old).await?, "ready", "the old copy went with a task on it");
        Ok(())
    })
    .await
}
