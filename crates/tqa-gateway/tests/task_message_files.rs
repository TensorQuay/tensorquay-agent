//! - GW-I-632: files that go with another task's message are placed in the target's workspace only once the target can
//!   take the message: refused for its model, its workspace or its full queue, nothing of it stays there, however often
//!   the agent tries (found by reading on 24 Dec 2026).
#[path = "support/fixture.rs"]
mod support;

use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, ConversationId};

/// One message may wait at a time.
const ONE_WAITS: &str = "[limits]\naction_capacity=1\n";

/// A task's workspace directory, made if it isn't there yet.
async fn directory(
    f: &Fixture,
    task: &ConversationId,
) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let id: uuid::Uuid =
        sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1::uuid")
            .bind(task.as_str())
            .fetch_one(&f.pool)
            .await?;
    let path = f
        .config_storage_root()
        .join("workspaces")
        .join(id.to_string());
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

/// `from` sends `to` its `notes.txt` under `key`: the status, and the error's code.
async fn send(
    f: &Fixture,
    (from, to): (&ConversationId, &ConversationId),
    key: &str,
) -> Result<(u16, Value), Box<dyn std::error::Error>> {
    let token = f.backend.token(from).ok_or("no token")?;
    let response = f
        .client
        .post(f.url(&format!("/runtime/tasks/{to}/messages")))
        .bearer_auth(token.expose_secret())
        .header("Idempotency-Key", key)
        .json(&json!({"text": "A quote, please.", "attachments": ["notes.txt"]}))
        .send()
        .await?;
    let status = response.status().as_u16();
    let answer: Value = response.json().await?;
    Ok((status, answer["error"]["code"].clone()))
}

/// Runs `statement` on the task's own row or its workspace's.
async fn change(f: &Fixture, statement: &'static str, task: &ConversationId) -> TestResult {
    let changed = sqlx::query(statement)
        .bind(task.as_str())
        .execute(&f.pool)
        .await?
        .rows_affected();
    assert_eq!(changed, 1, "{statement}");
    Ok(())
}

/// What the target can't take a message for, how it comes about, how it goes, and the refusal.
const REFUSALS: [(&str, &str, u16, &str); 3] = [
    (
        "UPDATE workspaces SET state='forking' WHERE id=(SELECT workspace_id FROM conversations WHERE id=$1::uuid)",
        "UPDATE workspaces SET state='ready' WHERE id=(SELECT workspace_id FROM conversations WHERE id=$1::uuid)",
        409,
        "workspace_not_ready",
    ),
    (
        "UPDATE workspaces SET quota_bytes=1048576, size_bytes=2097152, size_measured_at=CURRENT_TIMESTAMP WHERE id=(SELECT workspace_id FROM conversations WHERE id=$1::uuid)",
        "UPDATE workspaces SET quota_bytes=NULL, size_bytes=NULL, size_measured_at=NULL WHERE id=(SELECT workspace_id FROM conversations WHERE id=$1::uuid)",
        409,
        "workspace_quota",
    ),
    (
        "UPDATE conversations SET profile_id=gen_random_uuid(), profile_version=1, profile='{\"decision_engine\":\"gone\"}'::jsonb WHERE id=$1::uuid",
        "UPDATE conversations SET profile_id=NULL, profile_version=NULL, profile=NULL WHERE id=$1::uuid",
        409,
        "decision_engine_unavailable",
    ),
];

// TEST: GW-I-632
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_632_a_refused_message_leaves_no_file_in_the_target(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_WAITS, async |f| {
        let (owner, _) = f.admin().await?;
        let chat = f
            .gateway
            .create_for_user(owner.id, "Shop chat", "local")
            .await?;
        let sales = f
            .gateway
            .create_for_user(owner.id, "Sales quotes", "local")
            .await?;
        let _sender = f.runtime(&chat).await?;
        std::fs::write(directory(f, &chat.id).await?.join("notes.txt"), b"3 chairs")?;
        let uploads = directory(f, &sales.id).await?.join("uploads");
        let both = (&chat.id, &sales.id);

        for (n, (comes, goes, status, code)) in REFUSALS.into_iter().enumerate() {
            change(f, comes, &sales.id).await?;
            for again in 0..2 {
                assert_eq!(
                    send(f, both, &format!("refused-{n}-{again}")).await?,
                    (status, json!(code))
                );
                assert!(!uploads.join("notes.txt").exists(), "{code}");
            }
            change(f, goes, &sales.id).await?;
        }

        // No runtime takes the target's turns yet, so the first message waits and fills the queue.
        assert_eq!(send(f, both, "taken").await?, (200, Value::Null));
        assert_eq!(
            send(f, both, "one-too-many").await?,
            (429, json!("messages_waiting"))
        );
        let placed: Vec<_> = std::fs::read_dir(&uploads)?.collect::<Result<_, _>>()?;
        assert_eq!(placed.len(), 1, "only the taken message's file: {placed:?}");

        // And the message that was taken has its file.
        let mut target = f.runtime(&sales).await?;
        let ClientFrame::UserMessage { attachments, .. } = target.action().await? else {
            return Err("expected the message as the target's turn".into());
        };
        assert_eq!(attachments, ["uploads/notes.txt"]);
        Ok(())
    }))
    .await
}
