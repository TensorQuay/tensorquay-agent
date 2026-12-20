//! GW-I-534: a workspace is deleted in the same instant as something happens to a task on it. A message has the task's
//! row and then wants the workspace's; the delete took them the other way round.
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use same_instant::{hold_places, until_a_task_waits_for_its_place, until_this_waits};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::TestResult;
use uuid::Uuid;

type Error = Box<dyn std::error::Error>;

/// The workspace a task is on.
async fn workspace_of(
    pool: &PgPool,
    task: &tqa_types::ConversationId,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1::uuid")
        .bind(task.as_str())
        .fetch_one(pool)
        .await
}

// TEST: GW-I-534
/// The message has its task's row and waits for its place; the delete has come to wait for that row. Then the place is
/// free: the message is stored, and the delete takes the workspace with its task, as asked.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_534_a_workspace_s_delete_and_a_message_to_its_task_in_one_instant_both_get_their_answer(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (person, cookie) = f.admin().await?;
        let task = f.conversation(person.id).await?.id;
        let workspace = workspace_of(&f.pool, &task).await?;
        let places = hold_places(&f.pool).await?;
        let message = async {
            let path = format!("/api/v1/conversations/{task}/messages");
            let key = Uuid::now_v7().to_string();
            let body = json!({"text": "Take the second table too."});
            support::call(f, Method::POST, &path, &cookie, (Some(body), Some(&key))).await
        };
        let delete = async {
            until_a_task_waits_for_its_place(&f.pool).await?;
            let path = format!("/api/v1/workspaces/{workspace}?with_conversations=true");
            support::call(f, Method::DELETE, &path, &cookie, (None::<Value>, None)).await
        };
        let release = async {
            until_this_waits(
                &f.pool,
                "%FROM conversations WHERE workspace_id%FOR UPDATE%",
            )
            .await?;
            places.rollback().await?;
            Ok::<_, Error>(())
        };
        let (message, delete, release) = tokio::join!(message, delete, release);
        release?;
        let (message, delete) = (message?, delete?);
        assert_eq!(
            (message.0, delete.0),
            (202, 204),
            "the message: {}; the delete: {}",
            message.1,
            delete.1
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-534
/// A task that came onto the workspace after the delete looked at its tasks isn't one the person agreed to delete: the
/// delete is refused, and everything stays.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_534_a_task_that_comes_onto_the_workspace_meanwhile_is_never_deleted_with_it(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (person, cookie) = f.admin().await?;
        let task = f.conversation(person.id).await?.id;
        let other = f.conversation(person.id).await?.id;
        let workspace = workspace_of(&f.pool, &task).await?;
        let mut coming = f.pool.begin().await?;
        sqlx::query("SELECT id FROM workspaces WHERE id = $1 FOR UPDATE")
            .bind(workspace)
            .execute(&mut *coming)
            .await?;
        sqlx::query("UPDATE conversations SET workspace_id = $1 WHERE id = $2::uuid")
            .bind(workspace)
            .bind(other.as_str())
            .execute(&mut *coming)
            .await?;
        let delete = async {
            let path = format!("/api/v1/workspaces/{workspace}?with_conversations=true");
            support::call(f, Method::DELETE, &path, &cookie, (None::<Value>, None)).await
        };
        let arrive = async {
            until_this_waits(&f.pool, "%FROM workspaces WHERE id%FOR UPDATE%").await?;
            coming.commit().await?;
            Ok::<_, Error>(())
        };
        let (delete, arrive) = tokio::join!(delete, arrive);
        arrive?;
        let delete = delete?;
        assert_eq!(delete.0, 409, "{}", delete.1);
        assert!(
            delete.1.to_string().contains("workspace_in_use"),
            "{}",
            delete.1
        );
        let left: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM conversations WHERE workspace_id = $1 AND state = 'active'",
        )
        .bind(workspace)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(left, 2, "a task went with the workspace");
        Ok(())
    }))
    .await
}
