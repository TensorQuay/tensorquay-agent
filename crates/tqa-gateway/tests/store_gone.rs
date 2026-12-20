//! GW-I-546: a database gone after the gateway started: answers say `unreachable`, plain `/readyz` within 1 s, and once
//! it is back they answer again without a restart (the database-stops design, D4 and D7).
#[path = "support/outage.rs"]
mod outage;
#[path = "support/fixture.rs"]
mod support;

use serde_json::Value;
use sqlx::PgPool;
use std::time::Duration;
use support::TestResult;

// TEST: GW-I-546
#[sqlx::test]
#[ignore = "requires TQA_DATABASE_URL and DATABASE_URL"]
async fn gw_i_546_a_database_gone_after_the_start_is_named_unreachable_then_answers_again(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let read = format!("/api/v1/conversations/{}", task.id);
        outage::unavailable(f, async {
            // What a person meets: the shell's /auth/me, the task's read, the task list.
            for path in ["/api/v1/auth/me", read.as_str(), "/api/v1/conversations"] {
                let answer = f.get(path, &cookie).await?;
                let status = answer.status();
                let body: Value = answer.json().await?;
                assert_eq!(status, 503, "{path}: {body}");
                assert_eq!(body["error"]["code"], "store_unavailable");
                assert_eq!(body["error"]["reason"], "unreachable", "{path}: {body}");
            }
            // Plain /readyz on its own connection, bounded at 1 s: monitors and the installer poll it (D7). Other
            // requests keep the pool's own bound.
            let asked = std::time::Instant::now();
            let ready = f.client.get(f.url("/readyz")).send().await?;
            let took = asked.elapsed();
            assert_eq!(ready.status(), 503);
            let body: Value = ready.json().await?;
            assert_eq!(body["error"]["reason"], "unreachable", "{body}");
            assert!(
                took < tqa_testkit::deadline::scaled(Duration::from_secs(1)),
                "plain /readyz answered after {took:?}"
            );
            Ok(())
        })
        .await?;
        // Allowed again: the same gateway answers, no restart.
        let ready = f.client.get(f.url("/readyz")).send().await?;
        assert_eq!(ready.status(), 200);
        assert_eq!(f.get("/api/v1/conversations", &cookie).await?.status(), 200);
        Ok(())
    })
    .await
}
