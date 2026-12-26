//! GW-I-640 (F226, seen on 26 Dec 2026): a message past 64 KiB is refused with the word for it, `413 body_too_large`, so
//! the page can say "too long". It was `400 invalid_frame`, whose words tell the person to reload the page.
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use support::TestResult;
use tqa_types::MAX_USER_MESSAGE_BYTES;
use uuid::Uuid;

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_640_a_message_too_long_is_refused_as_too_long(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        let path = format!("/api/v1/conversations/{id}/messages");
        let key = Uuid::now_v7().to_string();
        // One byte over in plain letters; in Chinese, three bytes a character; and far over.
        for text in [
            "a".repeat(MAX_USER_MESSAGE_BYTES + 1),
            "\u{4f1a}".repeat(MAX_USER_MESSAGE_BYTES / 3 + 1),
            "a".repeat(200 * 1024),
        ] {
            let refused = f
                .action(&path, &cookie, Some(&key), &json!({"text": text}))
                .await?;
            assert_eq!(refused.status(), 413, "{} bytes", text.len());
            let body: Value = refused.json().await?;
            assert_eq!(body["error"]["code"], "body_too_large", "{body}");
        }
        let kept: i64 =
            sqlx::query_scalar("SELECT count(*) FROM idempotency WHERE route LIKE '%/messages'")
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(kept, 0, "nothing of a refused message is kept");
        // The longest there may be is taken, with the very key of the refused one.
        let longest = "a".repeat(MAX_USER_MESSAGE_BYTES);
        let taken = f
            .action(&path, &cookie, Some(&key), &json!({"text": longest}))
            .await?;
        assert_eq!(taken.status(), 202);
        // An empty one is another fault and keeps its answer.
        let other = Uuid::now_v7().to_string();
        let empty = f
            .action(&path, &cookie, Some(&other), &json!({"text": ""}))
            .await?;
        assert_eq!(empty.status(), 400);
        Ok(())
    })
    .await
}
