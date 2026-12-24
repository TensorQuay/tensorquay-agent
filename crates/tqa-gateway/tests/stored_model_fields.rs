//! A model stored by a later release, whose record has a setting this one doesn't know (GW-I-604): after a way back to
//! this release the gateway starts, uses the model without the setting, and its log names both. What an administrator
//! sends is still refused when it has an unknown setting.
#[path = "support/log_capture.rs"]
mod log_capture;
#[path = "support/fixture.rs"]
mod support;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{TestResult, call};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// One global capture for the process: the flag is logged from the gateway's start-up.
fn capture_logs() -> Result<log_capture::Capture> {
    static CAPTURE: std::sync::OnceLock<Option<log_capture::Capture>> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = log_capture::Capture::default();
            let subscriber = tracing_subscriber::fmt()
                .with_writer(capture.clone())
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .ok()
                .map(|()| capture)
        })
        .clone()
        .ok_or_else(|| "another global tracing subscriber was already set".into())
}

const PATH: &str = "/api/v1/admin/routes/later";

fn route() -> Value {
    json!({"protocol": "openai_chat", "base_url": "https://models.example/v1", "model": "m", "vision": true,
           "auth": {"kind": "none"}, "reasoning": {"field": "effort", "allowed": ["low"], "default": "low"}})
}

// TEST: GW-I-604
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_604_a_stored_model_with_a_later_releases_setting_keeps_the_gateway_starting(
    pool: PgPool,
) -> TestResult {
    let logs = capture_logs()?;
    support::run_restarting(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (status, body) = call(f, Method::PUT, PATH, &cookie, (Some(route()), None)).await?;
        assert_eq!(status, 201, "{body}");
        sqlx::query(
            "UPDATE model_routes SET document = document || '{\"later_setting\": \"its value\"}' \
             || jsonb_build_object('reasoning', document->'reasoning' || '{\"later_part\": 1}') WHERE name='later'",
        )
        .execute(&f.pool)
        .await?;
        f.restart().await?;
        let text = logs.text()?;
        for field in ["later_setting", "reasoning.later_part"] {
            let named: Vec<_> = text
                .lines()
                .filter(|line| line.contains(field))
                .collect();
            assert_eq!(named.len(), 1, "one line for {field}: {text}");
            assert!(named[0].contains("WARN") && named[0].contains("route=later"), "{}", named[0]);
        }
        assert!(!text.contains("its value"), "a value is never logged");
        // The model is listed and used with all its other settings.
        let (status, body) = call(f, Method::GET, "/api/v1/admin/routes", &cookie, (None, None)).await?;
        assert_eq!(status, 200, "{body}");
        let items = body["items"].as_array().ok_or("items")?;
        let model = items.iter().find(|item| item["name"] == "later").ok_or("listed")?;
        assert_eq!((&model["vision"], &model["reasoning"]["default"]), (&json!(true), &json!("low")), "{model}");
        assert!(model.get("later_setting").is_none(), "{model}");
        let export = f.client.get(f.url("/api/v1/admin/routes/export")).header("cookie", &cookie).send().await?;
        assert!(export.text().await?.contains("name = \"later\""), "in use");
        // What an administrator sends stays strict: a misspelt setting isn't dropped without a word.
        let mut unknown = route();
        unknown["version"] = model["version"].clone();
        unknown["later_setting"] = json!("its value");
        let (status, body) = call(f, Method::PUT, PATH, &cookie, (Some(unknown), None)).await?;
        assert_eq!(status, 400, "{body}");
        Ok(())
    })
    .await
}
