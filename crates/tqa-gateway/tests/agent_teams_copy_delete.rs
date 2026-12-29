//! A helper's own copy is deleted once nothing works in it; a person may start a task of their own on it, and then it
//! stays theirs. Each case holds that task's request after its task's row and before its commit (an uncommitted answer
//! under its key), and the copy's delete comes to wait for it:
//! - GW-I-539: the helper's task is deleted, and its copy with it (`conversations::service::remove`).
//! - GW-I-540: the helper is brought back with a fresh copy, and its old one goes (`teams::bring_back::delete_old_copy`).
//!
//! GW-I-553 holds the fresh copy's outcome instead: the old copy stays until the fresh one is ready, and when the fresh
//! one fails it is still there.
//! Its cases b to e: a failed fresh copy gives the helper its old one back; a ready one deletes the old one then, not
//! before; a restart while it is made ends it the same way; and a microVM's image copy ends through the same outcome.
#[path = "support/agent_team.rs"]
mod agent_team;
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;
use agent_team::*;
use reqwest::Method;
use same_instant::{side_pool, until_one_waits, until_this_waits};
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

/// The advisory lock a held copy outcome waits for.
const COPY_LOCK: i64 = 4_290_553;

/// Makes the outcome of every copy being made (`forking` to `ready` or `failed`) wait for [`COPY_LOCK`] while another
/// session holds it: the copy stays `forking` until the test lets it end.
async fn hold_copy_outcomes(
    f: &Fixture,
    side: &PgPool,
) -> Result<sqlx::pool::PoolConnection<Postgres>> {
    // The key is COPY_LOCK's (a literal: sqlx takes no formatted statement).
    sqlx::query(
        "CREATE FUNCTION held_copy_outcome() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_advisory_xact_lock_shared(4290553); RETURN NEW; END $$",
    )
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "CREATE TRIGGER held_copy_outcome BEFORE UPDATE OF state ON workspaces FOR EACH ROW \
         WHEN (OLD.state = 'forking' AND NEW.state <> 'forking') EXECUTE FUNCTION held_copy_outcome()",
    )
    .execute(&f.pool)
    .await?;
    let mut holder = side.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(COPY_LOCK)
        .execute(&mut *holder)
        .await?;
    Ok(holder)
}

/// Whether the purge may take `workspace` now: its own guard (`purge::purge_workspace`), deleted with no task on it.
/// A workspace already purged is gone, and counts too.
async fn purgeable(f: &Fixture, workspace: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM workspaces WHERE id = $1) OR EXISTS(SELECT 1 FROM workspaces w WHERE w.id = $1 \
         AND w.state = 'deleted' AND NOT EXISTS(SELECT 1 FROM conversations c WHERE c.workspace_id = w.id))",
    )
    .bind(workspace)
    .fetch_one(&f.pool)
    .await?)
}

// TEST: GW-I-553
/// The helper is brought back with a fresh copy, and nothing else works in its old one: the old copy stays while the
/// fresh one is being made, and stays when the fresh one fails (here over its quota), so the helper's files are never
/// in neither.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_553_an_old_copy_stays_until_its_fresh_one_is_ready(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        between_rounds(f, &t).await?;
        let old = workspace_of(f, &t.researcher.0).await?;
        let lead_files = workspace_of(f, &t.lead.0).await?;
        assert_ne!(old, lead_files, "the helper works in a copy of its own");
        assert_eq!(others_on(f, old, &t.researcher.0).await?, 0, "nothing else works in it");
        // The lead's files are over the fresh copy's quota (its source's own, 1 MiB), so the copy fails.
        sqlx::query("UPDATE workspaces SET quota_bytes = 1048576 WHERE id = $1")
            .bind(lead_files)
            .execute(&f.pool)
            .await?;
        let files = f.config_storage_root().join("workspaces").join(lead_files.to_string());
        std::fs::create_dir_all(&files)?;
        std::fs::write(files.join("big.bin"), vec![0_u8; 2 * 1024 * 1024])?;
        let side = side_pool(f).await?;
        let mut holder = hold_copy_outcomes(f, &side).await?;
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
        let brought = support::send_retrying(request).await?;
        assert_eq!(brought.0, 201, "the bring-back: {}", brought.1);
        let fresh = workspace_of(f, &t.researcher.0).await?;
        assert_ne!(fresh, old, "a fresh copy");
        // The answer is sent once the old copy's delete has returned; the fresh copy's outcome is held.
        assert_eq!(state_of(f, fresh).await?, "forking", "the fresh copy is still being made");
        let while_forking = purgeable(f, old).await?;
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(COPY_LOCK)
            .execute(&mut *holder)
            .await?;
        // A failed copy is "failed" only a moment: its outcome deletes it and gives the helper its old copy back
        // (GW-I-553 b). So the test waits for that outcome, which a ready copy never has, checking at every look that
        // the old copy is not purgeable, and not for the moment's state, which a slow runner reads after it.
        until_settled(f, old, async || {
            Ok(workspace_of(f, &t.researcher.0).await? == old)
        })
        .await?;
        assert_eq!(
            state_or_gone(f, fresh)
                .await?
                .as_deref()
                .unwrap_or("deleted"),
            "deleted",
            "the fresh copy, over its quota, failed and was deleted"
        );
        let after_failing = purgeable(f, old).await?;
        assert_eq!(
            (while_forking, after_failing),
            (false, false),
            "the old copy (state {:?}) was purgeable while the fresh one was forking, then once it failed",
            sqlx::query_scalar::<_, String>("SELECT state FROM workspaces WHERE id = $1")
                .bind(old)
                .fetch_optional(&f.pool)
                .await?
        );
        Ok(())
    })
    .await
}

/// The helper brought back with a fresh copy of its lead's files, under `key`.
async fn bring_back(f: &Fixture, t: &Team, key: &str, files: &str) -> Result<(u16, Value)> {
    let request = f
        .client
        .post(f.url("/runtime/teams/members"))
        .bearer_auth(&t.lead.1)
        .header("idempotency-key", key)
        .header("x-tqa-run-id", "r-5")
        .json(&json!({
            "role": "researcher", "workspace": "own_copy", "files": files,
            "brief": {"objective": "Check round two's totals.", "output": "A table.", "boundaries": "Read only."},
        }));
    support::send_retrying(request).await
}

/// The lead's files over the fresh copy's quota (its source's own, 1 MiB), so a copy of them fails: a folder's, or a
/// microVM's image.
async fn over_quota(f: &Fixture, lead_files: Uuid) -> TestResult {
    sqlx::query("UPDATE workspaces SET quota_bytes = 1048576 WHERE id = $1")
        .bind(lead_files)
        .execute(&f.pool)
        .await?;
    let workspaces = f.config_storage_root().join("workspaces");
    std::fs::create_dir_all(&workspaces)?;
    let big = vec![0_u8; 2 * 1024 * 1024];
    let files = workspaces.join(lead_files.to_string());
    std::fs::create_dir_all(&files)?;
    std::fs::write(files.join("big.bin"), big)?;
    Ok(())
}

/// The lead's files are an image that can't be copied: a link, which is never followed (GW-I-064). Its size refuses no copy
/// (GW-I-689).
fn image_is_a_link(f: &Fixture, lead_files: Uuid) -> TestResult {
    let workspaces = f.config_storage_root().join("workspaces");
    std::fs::create_dir_all(&workspaces)?;
    let elsewhere = workspaces.join("elsewhere.img");
    std::fs::write(&elsewhere, "an image")?;
    std::os::unix::fs::symlink(elsewhere, workspaces.join(format!("{lead_files}.ext4")))?;
    Ok(())
}

/// Waits (bounded) until `done`, checking `never` at each look: the old copy must not be purgeable meanwhile.
async fn until_settled<F: AsyncFn() -> Result<bool>>(
    f: &Fixture,
    old: Uuid,
    done: F,
) -> TestResult {
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        assert!(
            !purgeable(f, old).await?,
            "the old copy became purgeable ({:?})",
            state_or_gone(f, old).await?
        );
        if done().await? {
            return Ok(());
        }
        if tokio::time::Instant::now() > deadline {
            return Err("the copy's outcome was never applied".into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

async fn state_or_gone(f: &Fixture, workspace: Uuid) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT state FROM workspaces WHERE id = $1")
            .bind(workspace)
            .fetch_optional(&f.pool)
            .await?,
    )
}

/// The copy `fresh` still replaces: none once its outcome is applied, so the sweep never applies it again.
async fn replaces(f: &Fixture, fresh: Uuid) -> Result<Option<Uuid>> {
    Ok(sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT replaces_workspace FROM workspaces WHERE id = $1",
    )
    .bind(fresh)
    .fetch_optional(&f.pool)
    .await?
    .flatten())
}

/// The researcher's member state, and the `member_failed` notices its lead got.
async fn failed_member(f: &Fixture, t: &Team) -> Result<(String, i64)> {
    Ok(sqlx::query_as(
        "SELECT m.state, (SELECT count(*) FROM channel_messages n WHERE n.channel_id = a.channel_id \
         AND n.type = 'notice' AND n.body->>'kind' = 'member_failed') FROM agent_team_members m \
         JOIN agent_teams a ON a.id = m.team_id WHERE m.team_id = $1 AND m.name = 'researcher'",
    )
    .bind(t.id)
    .fetch_one(&f.pool)
    .await?)
}

// TEST: GW-I-553
/// b: a fresh copy that fails gives the helper its old copy back, its files as they were: the member fails and its
/// lead is told, as today, the failed copy is deleted, and bringing the helper back again keeps the old copy.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_553_b_a_failed_fresh_copy_gives_the_helper_its_old_copy_back(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        between_rounds(f, &t).await?;
        let old = workspace_of(f, &t.researcher.0).await?;
        let mine = f
            .config_storage_root()
            .join("workspaces")
            .join(old.to_string());
        std::fs::create_dir_all(&mine)?;
        std::fs::write(mine.join("round-one.md"), "The first round's table.")?;
        over_quota(f, workspace_of(f, &t.lead.0).await?).await?;
        let brought = bring_back(f, &t, "r-5:c-1", "fresh_copy").await?;
        assert_eq!(brought.0, 201, "the bring-back: {}", brought.1);
        let fresh = workspace_of(f, &t.researcher.0).await?;
        assert_ne!(fresh, old, "a fresh copy");
        until_settled(f, old, async || {
            Ok(workspace_of(f, &t.researcher.0).await? == old)
        })
        .await?;
        assert_eq!(
            state_of(f, old).await?,
            "ready",
            "the old copy is the helper's again"
        );
        assert_eq!(
            state_or_gone(f, fresh)
                .await?
                .as_deref()
                .unwrap_or("deleted"),
            "deleted",
            "the failed copy"
        );
        assert_eq!(
            failed_member(f, &t).await?,
            ("failed".to_owned(), 1),
            "the member failed, its lead told once"
        );
        assert_eq!(
            replaces(f, fresh).await?,
            None,
            "the outcome is applied once"
        );
        let again = bring_back(f, &t, "r-5:c-2", "keep").await?;
        assert_eq!(
            again.0, 201,
            "brought back again on its old copy: {}",
            again.1
        );
        assert_eq!(workspace_of(f, &t.researcher.0).await?, old);
        assert_eq!(
            std::fs::read_to_string(mine.join("round-one.md"))?,
            "The first round's table."
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-553
/// c: a fresh copy that ends ready deletes the old copy then, not when it is started.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_553_c_a_ready_fresh_copy_deletes_the_old_one_then(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        between_rounds(f, &t).await?;
        let old = workspace_of(f, &t.researcher.0).await?;
        let side = side_pool(f).await?;
        let mut holder = hold_copy_outcomes(f, &side).await?;
        let brought = bring_back(f, &t, "r-5:c-1", "fresh_copy").await?;
        assert_eq!(brought.0, 201, "the bring-back: {}", brought.1);
        let fresh = workspace_of(f, &t.researcher.0).await?;
        assert_eq!(
            state_of(f, fresh).await?,
            "forking",
            "the fresh copy is still being made"
        );
        assert_eq!(
            state_of(f, old).await?,
            "ready",
            "the old copy stays while the fresh one is made"
        );
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(COPY_LOCK)
            .execute(&mut *holder)
            .await?;
        let deadline = tokio::time::Instant::now() + support::liveness();
        while !purgeable(f, old).await? {
            if tokio::time::Instant::now() > deadline {
                return Err(format!(
                    "the old copy stayed ({:?}) once the fresh one was ready",
                    state_or_gone(f, old).await?
                )
                .into());
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(state_of(f, fresh).await?, "ready");
        assert_eq!(
            workspace_of(f, &t.researcher.0).await?,
            fresh,
            "the helper stays on its fresh copy"
        );
        assert_eq!(
            replaces(f, fresh).await?,
            None,
            "the outcome is applied once"
        );
        Ok(())
    })
    .await
}

/// Makes every copy's outcome fail to be stored, as when the gateway stops while it copies: the copy stays `forking`.
/// `copy_outcome_tries` counts the tries (a sequence: a refused statement doesn't undo it).
async fn lose_copy_outcomes(f: &Fixture) -> TestResult {
    sqlx::query("CREATE SEQUENCE copy_outcome_tries")
        .execute(&f.pool)
        .await?;
    sqlx::query(
        "CREATE FUNCTION lost_copy_outcome() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM nextval('copy_outcome_tries'); RAISE EXCEPTION 'the gateway stopped'; END $$",
    )
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "CREATE TRIGGER lost_copy_outcome BEFORE UPDATE OF state ON workspaces FOR EACH ROW \
         WHEN (OLD.state = 'forking' AND NEW.state <> 'forking') EXECUTE FUNCTION lost_copy_outcome()",
    )
    .execute(&f.pool)
    .await?;
    Ok(())
}

// TEST: GW-I-553
/// d: the gateway stops while the fresh copy is made. The old copy is never purgeable, and after the restart the copy
/// ends as one a restart cut short (failed): the helper is on its old copy again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_553_d_a_restart_while_the_fresh_copy_is_made_keeps_the_old_one(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        between_rounds(f, &t).await?;
        let old = workspace_of(f, &t.researcher.0).await?;
        lose_copy_outcomes(f).await?;
        let brought = bring_back(f, &t, "r-5:c-1", "fresh_copy").await?;
        assert_eq!(brought.0, 201, "the bring-back: {}", brought.1);
        let fresh = workspace_of(f, &t.researcher.0).await?;
        until_settled(f, old, async || {
            Ok(
                sqlx::query_scalar::<_, bool>("SELECT is_called FROM copy_outcome_tries")
                    .fetch_one(&f.pool)
                    .await?,
            )
        })
        .await?;
        assert_eq!(state_of(f, fresh).await?, "forking", "the outcome was lost");
        sqlx::query("DROP TRIGGER lost_copy_outcome ON workspaces")
            .execute(&f.pool)
            .await?;
        f.restart().await?;
        until_settled(f, old, async || {
            Ok(workspace_of(f, &t.researcher.0).await? == old)
        })
        .await?;
        assert_eq!(
            state_or_gone(f, fresh)
                .await?
                .as_deref()
                .unwrap_or("deleted"),
            "deleted",
            "the failed copy"
        );
        assert_eq!(
            failed_member(f, &t).await?,
            ("failed".to_owned(), 1),
            "the member failed, its lead told once"
        );
        assert_eq!(
            replaces(f, fresh).await?,
            None,
            "the outcome is applied once"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-553
/// e: a microVM workspace's fresh copy (an image copy) ends through the same outcome: failed, as its source is a
/// link, the helper is on its old copy again, which was never purgeable.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_553_e_a_microvm_image_copy_ends_through_the_same_outcome(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        between_rounds(f, &t).await?;
        let old = workspace_of(f, &t.researcher.0).await?;
        let lead_files = workspace_of(f, &t.lead.0).await?;
        sqlx::query("UPDATE workspaces SET backend = 'firecracker' WHERE id = $1")
            .bind(lead_files)
            .execute(&f.pool)
            .await?;
        image_is_a_link(f, lead_files)?;
        let brought = bring_back(f, &t, "r-5:c-1", "fresh_copy").await?;
        assert_eq!(brought.0, 201, "the bring-back: {}", brought.1);
        let fresh = workspace_of(f, &t.researcher.0).await?;
        assert_eq!(
            sqlx::query_scalar::<_, Option<String>>("SELECT backend FROM workspaces WHERE id = $1")
                .bind(fresh)
                .fetch_one(&f.pool)
                .await?
                .as_deref(),
            Some("firecracker"),
            "an image copy"
        );
        until_settled(f, old, async || {
            Ok(workspace_of(f, &t.researcher.0).await? == old)
        })
        .await?;
        assert_eq!(
            state_or_gone(f, fresh)
                .await?
                .as_deref()
                .unwrap_or("deleted"),
            "deleted",
            "the failed copy"
        );
        Ok(())
    })
    .await
}
