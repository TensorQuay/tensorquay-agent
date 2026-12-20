//! GW-I-533: an agent starts a helper in the same instant as a message to its task is stored. The message has the
//! task's row and then wants its workspace; the start copies the workspace and then wants the row.
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use same_instant::{hold_places, until_a_task_waits_for_its_place, until_this_waits};
use secrecy::ExposeSecret as _;
use serde_json::json;
use sqlx::PgPool;
use support::TestResult;
use uuid::Uuid;

type Error = Box<dyn std::error::Error>;

// TEST: GW-I-533
/// The message has the task's row and waits for its place; the helper's start has come to wait for that row. Then the
/// place is free, and both go through.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_533_a_helper_s_start_and_a_message_to_its_lead_in_one_instant_both_go_through(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[agent_teams]\nenabled = true\n",
        async |f| {
            let (person, cookie) = f.admin().await?;
            let lead = f.conversation(person.id).await?.id;
            let _runtime = f.runtime_for(&lead).await?;
            f.gateway
                .events()
                .append(&lead, support::started(1, "r-1")?)
                .await?;
            let token = f.started_sandbox_token(&lead).await?;
            let places = hold_places(&f.pool).await?;
            let message = async {
                let path = format!("/api/v1/conversations/{lead}/messages");
                let key = Uuid::now_v7().to_string();
                let body = json!({"text": "Take the second table too."});
                support::call(f, Method::POST, &path, &cookie, (Some(body), Some(&key))).await
            };
            let start = async {
                until_a_task_waits_for_its_place(&f.pool).await?;
                let response = f
                    .client
                    .post(f.url("/runtime/teams/members"))
                    .bearer_auth(token.expose_secret())
                    .header("idempotency-key", "c-1")
                    .header("x-tqa-run-id", "r-1")
                    .json(&json!({
                        "role": "researcher", "workspace": "own_copy",
                        "brief": {"objective": "Find the Q3 revenue by region.", "output": "A table.",
                                  "boundaries": "Don't edit the reports."},
                    }))
                    .send()
                    .await?;
                Ok::<_, Error>((response.status().as_u16(), response.text().await?))
            };
            let release = async {
                until_this_waits(&f.pool, "%FROM conversations WHERE id%FOR UPDATE%").await?;
                places.rollback().await?;
                Ok::<_, Error>(())
            };
            let (message, start, release) = tokio::join!(message, start, release);
            release?;
            let (message, start) = (message?, start?);
            assert_eq!(
                (message.0, start.0),
                (202, 201),
                "the message: {}; the start: {}",
                message.1,
                start.1
            );
            Ok(())
        },
    ))
    .await
}
