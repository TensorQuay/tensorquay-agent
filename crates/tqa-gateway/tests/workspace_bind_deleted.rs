//! GW-I-535: a task created on a workspace while that workspace is deleted (by its person, or by retention) is never
//! left active on the deleted workspace. GW-I-536: of two deletes of one workspace at once, the second finds it gone.
//! Each case holds the delete between its checks and its commit with a lock on the workspace's share, which the delete
//! removes last. GW-I-538: retention's sweep that comes to wait for a task being made on the workspace sees that task.
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use same_instant::{until_another_waits, until_done_or_waiting, until_this_waits};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use std::sync::atomic::{AtomicBool, Ordering};
use support::{Fixture, TestResult};
use uuid::Uuid;

type Error = Box<dyn std::error::Error>;

const SHARES: &str = "%DELETE FROM workspace_shares%";

/// A workspace of the person's own, with no task on it, shared with another person.
async fn shared_workspace(f: &Fixture, cookie: &str, owner: Uuid) -> Result<Uuid, Error> {
    let (created, body) = support::call(
        f,
        Method::POST,
        "/api/v1/workspaces",
        cookie,
        (Some(json!({"name": "Order book"})), None),
    )
    .await?;
    assert_eq!(created, 201, "{body}");
    let workspace: Uuid = body["id"].as_str().ok_or("id")?.parse()?;
    let (other, _) = f.member("other@example.invalid").await?;
    sqlx::query(
        "INSERT INTO workspace_shares (workspace_id, user_id, access, created_by) VALUES ($1, $2::uuid, 'read', $3::uuid)",
    )
    .bind(workspace)
    .bind(other.id.to_string())
    .bind(owner.to_string())
    .execute(&f.pool)
    .await?;
    Ok(workspace)
}

/// The workspace's share, held: a delete of the workspace waits there, after its checks and before its commit.
async fn hold_share(
    pool: &PgPool,
    workspace: Uuid,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut held = pool.begin().await?;
    sqlx::query("SELECT 1 FROM workspace_shares WHERE workspace_id = $1 FOR UPDATE")
        .bind(workspace)
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// A new task on the workspace, made once the delete waits at the share.
async fn task_on(f: &Fixture, cookie: &str, workspace: Uuid) -> Result<(u16, Value), Error> {
    until_this_waits(&f.pool, SHARES).await?;
    let body = json!({"title": "Second table", "model_route": "local", "workspace_id": workspace});
    let key = Uuid::now_v7().to_string();
    support::call(
        f,
        Method::POST,
        "/api/v1/conversations",
        cookie,
        (Some(body), Some(&key)),
    )
    .await
}

/// Active tasks on the workspace, whatever its state.
async fn active_tasks(pool: &PgPool, workspace: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT count(*) FROM conversations WHERE workspace_id = $1 AND state = 'active'",
    )
    .bind(workspace)
    .fetch_one(pool)
    .await
}

async fn state_of(pool: &PgPool, workspace: Uuid) -> Result<String, sqlx::Error> {
    sqlx::query_scalar("SELECT state FROM workspaces WHERE id = $1")
        .bind(workspace)
        .fetch_one(pool)
        .await
}

fn refused_not_ready(created: &(u16, Value)) {
    assert_eq!(created.0, 409, "the task: {}", created.1);
    assert!(
        created.1.to_string().contains("workspace_not_ready"),
        "{}",
        created.1
    );
}

// TEST: GW-I-535
/// The task's request read the workspace as ready and then waited for it; the delete committed first. The task is
/// refused, and none stands on the deleted workspace.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_535_a_task_made_while_its_workspace_is_deleted_is_refused(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (person, cookie) = f.admin().await?;
        let workspace = shared_workspace(f, &cookie, person.id).await?;
        let held = hold_share(&f.pool, workspace).await?;
        let path = format!("/api/v1/workspaces/{workspace}");
        let delete = support::call(f, Method::DELETE, &path, &cookie, (None::<Value>, None));
        let release = async {
            // The task's request waits too (for the workspace's row, or its insert for the workspace's key).
            until_another_waits(&f.pool, SHARES).await?;
            held.rollback().await?;
            Ok::<_, Error>(())
        };
        let (delete, created, release) =
            tokio::join!(delete, task_on(f, &cookie, workspace), release);
        release?;
        let (delete, created) = (delete?, created?);
        assert_eq!(delete.0, 204, "the delete: {}", delete.1);
        refused_not_ready(&created);
        assert_eq!(state_of(&f.pool, workspace).await?, "deleted");
        assert_eq!(
            active_tasks(&f.pool, workspace).await?,
            0,
            "a task stands on the deleted workspace"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-535
/// The same with retention's delete of an unused workspace.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_535_a_task_made_while_retention_deletes_its_workspace_is_refused(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, "[workspaces]\nretention_days=30\n", async |f| {
        let (person, cookie) = f.admin().await?;
        let workspace = shared_workspace(f, &cookie, person.id).await?;
        sqlx::query("UPDATE workspaces SET last_used_at = CURRENT_TIMESTAMP - make_interval(days => 31) WHERE id = $1")
            .bind(workspace)
            .execute(&f.pool)
            .await?;
        let held = hold_share(&f.pool, workspace).await?;
        // Retention's update doesn't stop the task's insert, which may go through at once: released when the task's
        // request is answered, or when it waits too.
        let done = AtomicBool::new(false);
        let created = async {
            let created = task_on(f, &cookie, workspace).await;
            done.store(true, Ordering::SeqCst);
            created
        };
        let release = async {
            until_this_waits(&f.pool, SHARES).await?;
            until_done_or_waiting(&f.pool, &done, 2).await?;
            held.rollback().await?;
            Ok::<_, Error>(())
        };
        let (swept, created, release) = tokio::join!(f.gateway.workspace_retention_now(), created, release);
        release?;
        let created = created?;
        assert_eq!(swept?, 1, "retention deleted the workspace");
        refused_not_ready(&created);
        assert_eq!(state_of(&f.pool, workspace).await?, "deleted");
        assert_eq!(active_tasks(&f.pool, workspace).await?, 0, "a task stands on the deleted workspace");
        Ok(())
    }))
    .await
}

// TEST: GW-I-536
/// Two deletes of one workspace at once: the second waits for the first, then finds the workspace gone (404), and the
/// audit holds one delete.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_536_the_second_of_two_deletes_at_once_finds_the_workspace_gone(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (person, cookie) = f.admin().await?;
        let workspace = shared_workspace(f, &cookie, person.id).await?;
        let held = hold_share(&f.pool, workspace).await?;
        let path = format!("/api/v1/workspaces/{workspace}");
        let first = support::call(f, Method::DELETE, &path, &cookie, (None::<Value>, None));
        let second = async {
            until_this_waits(&f.pool, SHARES).await?;
            support::call(f, Method::DELETE, &path, &cookie, (None::<Value>, None)).await
        };
        let release = async {
            until_another_waits(&f.pool, SHARES).await?;
            held.rollback().await?;
            Ok::<_, Error>(())
        };
        let (first, second, release) = tokio::join!(first, second, release);
        release?;
        let (first, second) = (first?, second?);
        assert_eq!((first.0, second.0), (204, 404), "the first: {}; the second: {}", first.1, second.1);
        let audited: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM admin_audit WHERE area = 'workspaces' AND item = $1 AND action = 'delete'",
        )
        .bind(workspace.to_string())
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(audited, 1, "the workspace's delete is audited once");
        Ok(())
    }))
    .await
}

/// Retention's sweep of the workspace: whichever of its statements waits for the workspace's row.
const SWEEP: [&str; 2] = [
    "%UPDATE workspaces w SET state='deleted', updated_at=%",
    "SELECT id FROM workspaces WHERE id=$1 FOR UPDATE",
];

/// A pool of the test's own, beside the gateway's: the hold and the looks at what waits must not take the connections
/// the requests and the gateway's sweeps wait in.
async fn side_pool(f: &Fixture) -> Result<PgPool, Error> {
    Ok(sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*f.pool.connect_options()).clone())
        .await?)
}

/// Waits until a statement like one of `patterns` waits for a lock.
async fn until_one_waits(side: &PgPool, patterns: &[&str]) -> Result<(), Error> {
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

// TEST: GW-I-538
/// The task first, retention second: the task's request holds the workspace's row and has stored its task, not yet
/// committed; retention's sweep comes to wait for the row. Once the task commits, retention must see it: the workspace
/// stays, with its files, and the task with it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_538_retention_after_a_task_made_on_the_workspace_leaves_it(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, "[workspaces]\nretention_days=30\n", async |f| {
        let (person, cookie) = f.admin().await?;
        let workspace = shared_workspace(f, &cookie, person.id).await?;
        let files = f.config_storage_root().join("workspaces").join(workspace.to_string());
        assert!(files.exists(), "the workspace's files are there to begin with");
        sqlx::query("UPDATE workspaces SET last_used_at = CURRENT_TIMESTAMP - make_interval(days => 31) WHERE id = $1")
            .bind(workspace)
            .execute(&f.pool)
            .await?;
        // The task's request is held at its last write, its answer under its key: after its workspace's row and its
        // task, before its commit.
        let key = "gw-i-538-second-table";
        let side = side_pool(f).await?;
        let mut held = side.begin().await?;
        sqlx::query(
            "INSERT INTO idempotency (key, user_id, route, response_status, response_body) VALUES ($1, $2, 'held', 200, '{}')",
        )
        .bind(key)
        .bind(person.id)
        .execute(&mut *held)
        .await?;
        let created = async {
            let body = json!({"title": "Second table", "model_route": "local", "workspace_id": workspace});
            support::call(f, Method::POST, "/api/v1/conversations", &cookie, (Some(body), Some(key))).await
        };
        let swept = async {
            until_this_waits(&side, "%INSERT INTO idempotency%").await?;
            Ok::<_, Error>(f.gateway.workspace_retention_now().await?)
        };
        let release = async {
            until_one_waits(&side, &SWEEP).await?;
            held.rollback().await?;
            Ok::<_, Error>(())
        };
        let (created, swept, release) = tokio::join!(created, swept, release);
        release?;
        let (created, swept) = (created?, swept?);
        assert_eq!(created.0, 201, "the task: {}", created.1);
        assert_eq!(swept, 0, "retention deleted a workspace with an active task");
        assert_eq!(state_of(&f.pool, workspace).await?, "ready");
        assert_eq!(active_tasks(&f.pool, workspace).await?, 1);
        assert!(files.exists(), "the workspace's files are gone");
        Ok(())
    }))
    .await
}
