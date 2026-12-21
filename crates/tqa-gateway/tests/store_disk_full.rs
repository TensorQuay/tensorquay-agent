//! GW-I-545: while the database's disk is full, a `503 store_unavailable` says so in its `reason`, plain `/readyz` too
//! once the database is gone, and the gateway logs it once, never with the database's own text (the database-stops
//! design, D4 and D5).
#[path = "support/log_capture.rs"]
mod log_capture;
#[path = "support/outage.rs"]
mod outage;
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use support::TestResult;

/// The process's subscriber at the gateway's own default filter, so it also sees spawned tasks.
fn capture_logs() -> Result<log_capture::Capture, Box<dyn std::error::Error>> {
    static CAPTURE: std::sync::OnceLock<Option<log_capture::Capture>> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = log_capture::Capture::default();
            let filter = tqa_gateway::logging::filter(None).ok()?;
            let subscriber = tracing_subscriber::fmt()
                .with_writer(capture.clone())
                .with_ansi(false)
                .with_env_filter(filter)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .ok()
                .map(|()| capture)
        })
        .clone()
        .ok_or_else(|| "another global tracing subscriber was already set".into())
}

// TEST: GW-I-545
#[sqlx::test]
#[ignore = "requires TQA_DATABASE_URL and DATABASE_URL"]
async fn gw_i_545_a_full_disk_is_named_in_the_answer_and_in_readyz(pool: PgPool) -> TestResult {
    let capture = capture_logs()?;
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        // A new task's row fails as on a full disk; the server's message carries a made-up value that is never shown.
        sqlx::raw_sql(
            "CREATE FUNCTION f63_full() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             RAISE EXCEPTION 'could not extend file f63-made-up-7' USING ERRCODE = 'disk_full'; END $$;
             CREATE TRIGGER f63_full BEFORE INSERT ON conversations FOR EACH ROW EXECUTE FUNCTION f63_full();
             CREATE TRIGGER f63_full BEFORE INSERT ON sessions FOR EACH ROW EXECUTE FUNCTION f63_full();",
        )
        .execute(&f.pool)
        .await?;
        // Sign-in, the page an administrator meets first, says it before anything else can.
        let signed = f
            .post(
                "/api/v1/auth/login",
                &json!({"email": "admin@example.invalid", "password": f.password()}),
            )
            .await?;
        let status = signed.status();
        let body: Value = signed.json().await?;
        assert_eq!(status, 503, "{body}");
        assert_eq!(body["error"]["reason"], "disk_full", "{body}");
        let create = json!({"title": "Full", "model_route": "local"});
        for key in ["f63-full-1", "f63-full-2"] {
            let refused = f
                .action("/api/v1/conversations", &cookie, Some(key), &create)
                .await?;
            let status = refused.status();
            let retry = refused.headers().contains_key("retry-after");
            let body: Value = refused.json().await?;
            assert_eq!(status, 503, "{body}");
            assert!(retry);
            assert_eq!(body["error"]["code"], "store_unavailable");
            assert_eq!(body["error"]["reason"], "disk_full", "{body}");
            assert!(!body.to_string().contains("f63-made-up"), "{body}");
        }
        // PostgreSQL then stops, as it does once its log can't grow: plain /readyz names the same reason, no sign-in.
        outage::unavailable(f, async {
            let ready = f.client.get(f.url("/readyz")).send().await?;
            assert_eq!(ready.status(), 503);
            let body: Value = ready.json().await?;
            assert_eq!(body["error"]["reason"], "disk_full", "{body}");
            Ok(())
        })
        .await?;
        Ok(())
    })
    .await?;
    let log = capture.text()?;
    let warned: Vec<_> = log
        .lines()
        .filter(|line| line.contains("the database reported that its disk is full"))
        .collect();
    assert_eq!(warned.len(), 1, "once, not per refusal: {warned:?}");
    assert!(warned[0].contains("53100"), "{warned:?}");
    assert!(
        !log.contains("f63-made-up"),
        "never the database's own text"
    );
    Ok(())
}
