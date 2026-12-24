//! GW-I-599: a model that Save accepts and Check route passes can start a task. A model whose allowed reasoning levels
//! named one twice was saved and checked, and then every task on it ended before its first message: the runtime's own
//! rules, which the task's start applies, refused it. Now Save and Check route ask those same rules, and a level named
//! twice counts once, also in a model stored before.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tqa_testkit::{FakeModelServer, Script, Scripted};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const LEVELS: [&str; 6] = ["low", "medium", "high", "xhigh", "max", "max"];
const ONCE: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// A model's record as Save takes it, with these levels, the first the default.
fn model(name: &str, levels: &[String]) -> Value {
    json!({"protocol": "openai_responses", "base_url": "https://models.example/v1", "model": name,
           "auth": {"kind": "none"},
           "reasoning": {"field": "reasoning_effort", "allowed": levels, "default": levels[0]}})
}

fn owned(levels: &[&str]) -> Vec<String> {
    levels.iter().map(ToString::to_string).collect()
}

async fn save(f: &Fixture, cookie: &str, name: &str, body: Value) -> Result<(u16, Value)> {
    let path = format!("/api/v1/admin/routes/{name}");
    call(f, Method::PUT, &path, cookie, (Some(body), None)).await
}

/// Starts a task on `route` and links its runtime: the session it was given.
async fn session(f: &Fixture, cookie: &str, route: &str) -> Result<Value> {
    let body = json!({"title": "Try it", "model_route": route});
    let path = "/api/v1/conversations";
    let key = format!("start-{route}");
    let (status, made) = call(f, Method::POST, path, cookie, (Some(body), Some(&key))).await?;
    assert_eq!(status, 201, "{made}");
    let id = made["id"].as_str().ok_or("id")?.parse()?;
    let runtime = f
        .runtime_for(&id)
        .await
        .map_err(|error| format!("no task starts on {route}: {error}"))?;
    Ok(runtime.config.clone())
}

// TEST: GW-I-599
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_599_a_level_named_twice_is_saved_once_and_its_tasks_start(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (status, saved) = save(f, &cookie, "twice", model("m", &owned(&LEVELS))).await?;
        assert_eq!(status, 201, "{saved}");
        let config = session(f, &cookie, "twice").await?;
        assert_eq!(
            config["route"]["reasoning"]["allowed"],
            json!(ONCE),
            "in the same order"
        );
        assert_eq!(config["route"]["reasoning"]["default"], "low");
        assert_eq!(saved["reasoning"]["allowed"], json!(ONCE));
        let kept: Value =
            sqlx::query_scalar("SELECT document FROM model_routes WHERE name='twice'")
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(kept["reasoning"]["allowed"], json!(ONCE));
        Ok(())
    })
    .await
}

/// `twice` as a release before this one stored it, and `other`, which falls back to it.
fn stored_before() -> std::result::Result<tqa_llm::Registry, tqa_llm::RegistryError> {
    tqa_llm::Registry::from_toml(
        "[[routes]]\nname='twice'\nprotocol='openai_responses'\nbase_url='https://models.example/v1'\nmodel='m'\n\
         auth={kind='none'}\n\
         reasoning={field='reasoning_effort',allowed=['low','medium','high','xhigh','max','max'],default='max'}\n\
         [[routes]]\nname='other'\nprotocol='openai_chat'\nbase_url='https://models.example/v1'\nmodel='o'\n\
         auth={kind='none'}\nfallbacks=['twice']\n",
    )
}

// TEST: GW-I-599
/// Without a touch: the stored record stays as it is, and what is read from it names each level once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_599_a_model_stored_before_starts_its_tasks_without_a_touch(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(stored_before()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let (kept, version): (Value, i64) =
            sqlx::query_as("SELECT document,version FROM model_routes WHERE name='twice'")
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(
            kept["reasoning"]["allowed"],
            json!(LEVELS),
            "as it was stored"
        );
        let config = session(f, &cookie, "twice").await?;
        assert_eq!(config["route"]["reasoning"]["allowed"], json!(ONCE));
        assert_eq!(config["route"]["reasoning"]["default"], "max");
        // A model that only falls back to it had the same end.
        let config = session(f, &cookie, "other").await?;
        assert_eq!(
            config["fallback_routes"][0]["reasoning"]["allowed"],
            json!(ONCE)
        );
        // The pages read the same: the model picker's list and the model's own page.
        for path in ["/api/v1/models", "/api/v1/admin/routes"] {
            let list: Value = f.get(path, &cookie).await?.json().await?;
            let items = list["items"].as_array().ok_or("items")?;
            let twice = items
                .iter()
                .find(|item| item["name"] == "twice")
                .ok_or("twice")?;
            assert_eq!(twice["reasoning"]["allowed"], json!(ONCE), "{path}");
        }
        let after: i64 = sqlx::query_scalar("SELECT version FROM model_routes WHERE name='twice'")
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(after, version, "nobody saved it");
        Ok(())
    })
    .await
}

/// `count` levels, each of `bytes` bytes and none like another.
fn levels(count: usize, bytes: usize) -> Vec<String> {
    (0..count).map(|n| format!("{n:0>bytes$}")).collect()
}

// TEST: GW-I-599
/// What a task's start refuses, Save refuses, with the field; what Save takes, starts.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_599_save_refuses_what_no_task_could_start_on(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (reasoning, long) = (
            ("reasoning", "reasoning_invalid"),
            ("model", "value_too_long"),
        );
        for (what, body, (field, reason)) in [
            ("17 levels", model("m", &levels(17, 2)), reasoning),
            ("a level of 65 bytes", model("m", &levels(2, 65)), reasoning),
            (
                "an empty level",
                model("m", &owned(&["low", ""])),
                reasoning,
            ),
            (
                "a model name of 257 bytes",
                model(&"m".repeat(257), &owned(&ONCE)),
                long,
            ),
        ] {
            let (status, refused) = save(f, &cookie, "refused", body).await?;
            let detail = &refused["error"]["details"][0];
            assert_eq!(
                (status, &detail["field"], &detail["reason"]),
                (400, &json!(field), &json!(reason)),
                "{what}: {refused}"
            );
        }
        let stored: i64 =
            sqlx::query_scalar("SELECT count(*) FROM model_routes WHERE name='refused'")
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(stored, 0);
        // Right at each bound: saved, and a task starts on it.
        let most = levels(16, 64);
        let (status, saved) = save(f, &cookie, "most", model(&"m".repeat(256), &most)).await?;
        assert_eq!(status, 201, "{saved}");
        assert_eq!(
            session(f, &cookie, "most").await?["route"]["reasoning"]["allowed"],
            json!(most)
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-599
/// A model stored before, which no rule can tidy: the gateway starts all the same, the other models' tasks too, and Check
/// route says that this one can't work, though its server answers.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_599_check_route_fails_where_a_task_would(pool: PgPool) -> TestResult {
    let answer = || Script::new(vec![Scripted::Text("ok".into())]);
    let server = FakeModelServer::start(
        vec![answer(), answer(), answer()],
        std::sync::Arc::new(tqa_llm::TokioSleeper),
    )
    .await?;
    let many = levels(17, 2).join("','");
    let registry = tqa_llm::Registry::from_toml(&format!(
        "[[routes]]\nname='many'\nprotocol='openai_chat'\nbase_url='{url}'\nmodel='m'\nauth={{kind='none'}}\n\
         native_tools=false\nreasoning={{field='reasoning_effort',allowed=['{many}'],default='00'}}\n\
         [[routes]]\nname='fine'\nprotocol='openai_chat'\nbase_url='{url}'\nmodel='m'\nauth={{kind='none'}}\n\
         native_tools=false\nreasoning={{field='reasoning_effort',allowed=['low'],default='low'}}\n",
        url = server.base_url()
    ))?;
    support::run_configured(pool, Some(registry), "", async |f| {
        let (_, cookie) = f.admin().await?;
        session(f, &cookie, "fine").await?;
        for (name, ok) in [("fine", true), ("many", false)] {
            let path = format!("/api/v1/admin/routes/{name}/probe");
            let key = format!("check-{name}");
            let (status, body) = call(
                f,
                Method::POST,
                &path,
                &cookie,
                (Some(json!({})), Some(&key)),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
            let seen = &body["probe"]["observed"];
            assert_eq!(seen["ok"], ok, "{name}: {seen}");
            if !ok {
                assert_eq!(seen["failure"]["code"], "configuration", "{seen}");
                let detail = seen["failure"]["detail"].as_str().unwrap_or_default();
                assert!(detail.starts_with("reasoning: "), "{detail}");
            }
        }
        Ok(())
    })
    .await
}
