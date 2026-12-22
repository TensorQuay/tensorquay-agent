//! ADR-0047: a task keeps a reasoning level chosen among its route's allowed levels; the gateway sends it to the
//! runtime as the route snapshot's `reasoning.default`, in `session.config` and in `session.update`.
#[path = "support/fixture.rs"]
mod support;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `gpt` takes an effort (low, medium, high; medium by default), `careful` a budget per level (low by default), `plain`
/// no level. `gpt` falls back to `careful`.
fn registry() -> std::result::Result<tqa_llm::Registry, tqa_llm::RegistryError> {
    tqa_llm::Registry::from_toml(
        "[[routes]]\nname='gpt'\nprotocol='openai_responses'\nbase_url='https://models.example/v1'\nmodel='g'\n\
         auth={kind='none'}\nfallbacks=['careful']\n\
         reasoning={field='reasoning_effort',allowed=['low','medium','high'],default='medium'}\n\
         [[routes]]\nname='careful'\nprotocol='anthropic_messages'\nbase_url='https://models.example/v1'\nmodel='c'\n\
         auth={kind='none'}\nmax_output=16384\n\
         reasoning={field='thinking',allowed=['low','high'],default='low',budget_tokens={low=2048,high=8192}}\n\
         [[routes]]\nname='plain'\nprotocol='openai_chat'\nbase_url='https://models.example/v1'\nmodel='p'\n\
         auth={kind='none'}\n",
    )
}

async fn create(f: &Fixture, cookie: &str, key: &str, body: Value) -> Result<(u16, Value)> {
    call(
        f,
        Method::POST,
        "/api/v1/conversations",
        cookie,
        (Some(body), Some(key)),
    )
    .await
}

async fn patch(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    key: &str,
    body: Value,
) -> Result<(u16, Value)> {
    let path = format!("/api/v1/conversations/{id}");
    call(f, Method::PATCH, &path, cookie, (Some(body), Some(key))).await
}

async fn stored(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Value> {
    let (status, body) = call(
        f,
        Method::GET,
        &format!("/api/v1/conversations/{id}"),
        cookie,
        (None, None),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    Ok(body)
}

fn id_of(created: &Value) -> Result<ConversationId> {
    Ok(created["id"].as_str().ok_or("id")?.parse()?)
}

/// The level a fresh session of the task gets: its route's and each fallback's `reasoning.default`.
async fn session_levels(f: &Fixture, id: &ConversationId) -> Result<(Value, Vec<Value>)> {
    let runtime = f.runtime_for(id).await?;
    let route = runtime.config["route"]["reasoning"]["default"].clone();
    let fallbacks = runtime.config["fallback_routes"]
        .as_array()
        .map(|all| {
            all.iter()
                .map(|fallback| fallback["reasoning"]["default"].clone())
                .collect()
        })
        .unwrap_or_default();
    drop(runtime);
    Ok((route, fallbacks))
}

/// The refusal's single detail, as `(field, reason)`.
fn refusal(body: &Value) -> (Value, Value, Value) {
    let detail = &body["error"]["details"][0];
    (
        body["error"]["code"].clone(),
        detail["field"].clone(),
        detail["reason"].clone(),
    )
}

// TEST: GW-I-560
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_560_a_task_started_with_a_level_keeps_it_and_its_runtime_gets_it(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let (status, created) = create(
            f,
            &cookie,
            "high",
            json!({"title": "Careful", "model_route": "gpt", "reasoning_level": "high"}),
        )
        .await?;
        assert_eq!(status, 201, "{created}");
        assert_eq!(created["reasoning_level"], "high");
        let id = id_of(&created)?;
        assert_eq!(stored(f, &cookie, &id).await?["reasoning_level"], "high");
        // The fallback allows `high` too, so it gets the same level.
        assert_eq!(
            session_levels(f, &id).await?,
            (json!("high"), vec![json!("high")])
        );
        // Without a level: the route's default, and the API says none was chosen.
        let (status, plain) = create(
            f,
            &cookie,
            "none",
            json!({"title": "Quick", "model_route": "gpt"}),
        )
        .await?;
        assert_eq!(status, 201, "{plain}");
        assert_eq!(plain["reasoning_level"], Value::Null);
        assert_eq!(
            session_levels(f, &id_of(&plain)?).await?,
            (json!("medium"), vec![json!("low")])
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-561
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_561_a_level_the_route_does_not_allow_is_refused_and_nothing_is_created(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        for (key, route, level) in [
            ("max", "gpt", "max"),
            ("plain", "plain", "low"),
            ("case", "gpt", "HIGH"),
        ] {
            let (status, refused) = create(
                f,
                &cookie,
                key,
                json!({"title": "T", "model_route": route, "reasoning_level": level}),
            )
            .await?;
            assert_eq!(status, 400, "{refused}");
            assert_eq!(
                refusal(&refused),
                (
                    json!("invalid_request"),
                    json!("reasoning_level"),
                    json!("level_not_allowed")
                )
            );
        }
        let (status, list) = call(
            f,
            Method::GET,
            "/api/v1/conversations",
            &cookie,
            (None, None),
        )
        .await?;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list["items"].as_array().map(Vec::len), Some(0), "{list}");
        Ok(())
    })
    .await
}

// TEST: GW-I-562
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_562_a_level_changes_between_runs_and_reaches_the_runtime(pool: PgPool) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let (_, created) = create(
            f,
            &cookie,
            "one",
            json!({"title": "T", "model_route": "gpt"}),
        )
        .await?;
        let id = id_of(&created)?;
        let mut runtime = f.runtime_for(&id).await?;
        let (status, changed) =
            patch(f, &cookie, &id, "low", json!({"reasoning_level": "low"})).await?;
        assert_eq!(status, 200, "{changed}");
        assert_eq!(changed["reasoning_level"], "low");
        let Some(ClientFrame::SessionUpdate {
            route,
            fallback_routes,
        }) = runtime.try_action(support::liveness()).await?
        else {
            return Err("a changed level must reach the live runtime as session.update".into());
        };
        assert_eq!(
            route
                .reasoning
                .map(|reasoning| reasoning.default)
                .as_deref(),
            Some("low")
        );
        let fallback: Vec<_> = fallback_routes
            .into_iter()
            .filter_map(|fallback| fallback.reasoning)
            .collect();
        assert_eq!(
            fallback.first().map(|reasoning| reasoning.default.as_str()),
            Some("low")
        );
        // A level not allowed is refused, and the stored one stays.
        let (status, refused) =
            patch(f, &cookie, &id, "max", json!({"reasoning_level": "max"})).await?;
        assert_eq!(status, 400, "{refused}");
        assert_eq!(refusal(&refused).2, json!("level_not_allowed"));
        // During a run the change is refused, as a route change is.
        runtime
            .send(&ServerFrame::Event {
                seq: 1u64.into(),
                run_id: None,
                step: None,
                ts: "2026-12-21T00:00:00Z".into(),
                event: Event::RunStarted {
                    run_id: "run-1".parse()?,
                },
            })
            .await?;
        f.until_sequence(&id, 1).await?;
        let (status, busy) =
            patch(f, &cookie, &id, "high", json!({"reasoning_level": "high"})).await?;
        assert_eq!(status, 409, "{busy}");
        assert_eq!(busy["error"]["code"], "run_active");
        runtime
            .send(&ServerFrame::Event {
                seq: 2u64.into(),
                run_id: None,
                step: None,
                ts: "2026-12-21T00:00:01Z".into(),
                event: Event::RunCompleted {
                    run_id: "run-1".parse()?,
                },
            })
            .await?;
        f.until_sequence(&id, 2).await?;
        // null goes back to the route's default.
        let (status, back) =
            patch(f, &cookie, &id, "default", json!({"reasoning_level": null})).await?;
        assert_eq!(status, 200, "{back}");
        assert_eq!(back["reasoning_level"], Value::Null);
        let Some(ClientFrame::SessionUpdate { route, .. }) =
            runtime.try_action(support::liveness()).await?
        else {
            return Err("going back to the default must reach the live runtime".into());
        };
        assert_eq!(
            route
                .reasoning
                .map(|reasoning| reasoning.default)
                .as_deref(),
            Some("medium")
        );
        assert_eq!(
            stored(f, &cookie, &id).await?["reasoning_level"],
            Value::Null
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-563
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_563_a_model_change_keeps_the_level_only_where_the_new_route_allows_it(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let (_, created) = create(
            f,
            &cookie,
            "one",
            json!({"title": "T", "model_route": "gpt", "reasoning_level": "high"}),
        )
        .await?;
        let id = id_of(&created)?;
        // careful allows high: kept.
        let (status, kept) = patch(f, &cookie, &id, "careful", json!({"route": "careful"})).await?;
        assert_eq!(status, 200, "{kept}");
        assert_eq!(kept["reasoning_level"], "high");
        assert_eq!(session_levels(f, &id).await?.0, json!("high"));
        // plain allows none: back to its default (none), and the answer says so.
        let (status, dropped) = patch(f, &cookie, &id, "plain", json!({"route": "plain"})).await?;
        assert_eq!(status, 200, "{dropped}");
        assert_eq!(dropped["reasoning_level"], Value::Null);
        assert_eq!(session_levels(f, &id).await?.0, Value::Null);
        // Back on gpt the level isn't restored: the route's default applies.
        let (status, again) = patch(f, &cookie, &id, "gpt", json!({"route": "gpt"})).await?;
        assert_eq!(status, 200, "{again}");
        assert_eq!(again["reasoning_level"], Value::Null);
        assert_eq!(session_levels(f, &id).await?.0, json!("medium"));
        // A route and a level together: the level is checked against the new route.
        let (status, refused) = patch(
            f,
            &cookie,
            &id,
            "both-bad",
            json!({"route": "careful", "reasoning_level": "medium"}),
        )
        .await?;
        assert_eq!(status, 400, "{refused}");
        let (status, both) = patch(
            f,
            &cookie,
            &id,
            "both",
            json!({"route": "careful", "reasoning_level": "high"}),
        )
        .await?;
        assert_eq!(status, 200, "{both}");
        assert_eq!(
            (&both["model_route"], &both["reasoning_level"]),
            (&json!("careful"), &json!("high"))
        );
        Ok(())
    })
    .await
}

/// Puts `gpt` back with `allowed` as its levels (medium stays the default), as the Models page does.
async fn gpt_levels(f: &Fixture, cookie: &str, allowed: &[&str]) -> TestResult {
    let (status, routes) =
        call(f, Method::GET, "/api/v1/admin/routes", cookie, (None, None)).await?;
    assert_eq!(status, 200, "{routes}");
    let version = routes["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "gpt"))
        .map(|item| item["version"].clone())
        .ok_or("gpt")?;
    let body = json!({"protocol": "openai_responses", "base_url": "https://models.example/v1", "model": "g",
        "auth": {"kind": "none"}, "fallbacks": ["careful"], "version": version,
        "reasoning": {"field": "reasoning_effort", "allowed": allowed, "default": "medium"}});
    let (status, answer) = call(
        f,
        Method::PUT,
        "/api/v1/admin/routes/gpt",
        cookie,
        (Some(body), None),
    )
    .await?;
    assert_eq!(status, 200, "{answer}");
    Ok(())
}

// TEST: GW-I-564
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_564_a_route_that_stops_allowing_a_level_gives_its_tasks_the_default(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let (_, high) = create(
            f,
            &cookie,
            "high",
            json!({"title": "H", "model_route": "gpt", "reasoning_level": "high"}),
        )
        .await?;
        let (_, low) = create(
            f,
            &cookie,
            "low",
            json!({"title": "L", "model_route": "gpt", "reasoning_level": "low"}),
        )
        .await?;
        let (high, low) = (id_of(&high)?, id_of(&low)?);
        let mut live = f.runtime_for(&high).await?;
        gpt_levels(f, &cookie, &["low", "medium"]).await?;
        // The task whose level went hears the route's default; the other keeps its own.
        let Some(ClientFrame::SessionUpdate { route, .. }) =
            live.try_action(support::liveness()).await?
        else {
            return Err("the open task must hear the changed route".into());
        };
        assert_eq!(
            route
                .reasoning
                .map(|reasoning| reasoning.default)
                .as_deref(),
            Some("medium")
        );
        drop(live);
        assert_eq!(
            stored(f, &cookie, &high).await?["reasoning_level"],
            Value::Null
        );
        assert_eq!(stored(f, &cookie, &low).await?["reasoning_level"], "low");
        assert_eq!(session_levels(f, &high).await?.0, json!("medium"));
        assert_eq!(session_levels(f, &low).await?.0, json!("low"));
        // Allowing it again doesn't bring a cleared level back.
        gpt_levels(f, &cookie, &["low", "medium", "high"]).await?;
        assert_eq!(
            stored(f, &cookie, &high).await?["reasoning_level"],
            Value::Null
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-565
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_565_a_profile_that_sets_a_level_gives_it_and_keeps_it(pool: PgPool) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let body = json!({"name": "careful", "display_name": "Careful", "model_route": "gpt", "reasoning_level": "high"});
        let (status, profile) = call(f, Method::POST, "/api/v1/profiles", &cookie, (Some(body), None)).await?;
        assert_eq!(status, 201, "{profile}");
        assert_eq!(profile["reasoning_level"], "high");
        let (status, created) =
            create(f, &cookie, "one", json!({"title": "T", "profile": profile["id"].clone()})).await?;
        assert_eq!(status, 201, "{created}");
        assert_eq!(created["reasoning_level"], "high");
        let sets = created["profile"]["sets"].as_array().cloned().unwrap_or_default();
        assert!(sets.contains(&json!("reasoning_level")), "{created}");
        let id = id_of(&created)?;
        assert_eq!(session_levels(f, &id).await?.0, json!("high"));
        let (status, refused) = patch(f, &cookie, &id, "low", json!({"reasoning_level": "low"})).await?;
        assert_eq!(status, 422, "{refused}");
        assert_eq!(refusal(&refused), (json!("set_by_profile"), json!("reasoning_level"), json!("set_by_profile")));
        let (status, cleared) = patch(f, &cookie, &id, "null", json!({"reasoning_level": null})).await?;
        assert_eq!(status, 422, "{cleared}");
        let (status, same) = patch(f, &cookie, &id, "same", json!({"reasoning_level": "high"})).await?;
        assert_eq!(status, 200, "{same}");
        // Creating with another level than the profile's is refused too.
        let (status, other) = create(f, &cookie, "two",
            json!({"title": "T", "profile": profile["id"].clone(), "reasoning_level": "low"})).await?;
        assert_eq!(status, 422, "{other}");
        // A profile level its route doesn't allow, or without a route, is refused.
        for (name, body) in [
            ("bad-level", json!({"name": "bad-level", "display_name": "bad-level", "model_route": "gpt", "reasoning_level": "max"})),
            ("no-route", json!({"name": "no-route", "display_name": "no-route", "reasoning_level": "high"})),
            ("plain-route", json!({"name": "plain-route", "display_name": "plain-route", "model_route": "plain", "reasoning_level": "low"})),
        ] {
            let (status, refused) = call(f, Method::POST, "/api/v1/profiles", &cookie, (Some(body), None)).await?;
            assert_eq!(status, 400, "{name}: {refused}");
            assert_eq!(refused["error"]["details"][0]["field"], "reasoning_level", "{name}: {refused}");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-566
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_566_existing_tasks_read_no_level_and_their_runtime_gets_the_route_as_before(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (owner, cookie) = f.admin().await?;
        // A task made the way an earlier release made them: no level stored.
        let task = f.gateway.create_for_user(owner.id, "Old", "gpt").await?;
        let level: Option<String> =
            sqlx::query_scalar("SELECT reasoning_level FROM conversations WHERE id=$1")
                .bind(uuid::Uuid::parse_str(task.id.as_str())?)
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(level, None);
        assert_eq!(
            stored(f, &cookie, &task.id).await?["reasoning_level"],
            Value::Null
        );
        assert_eq!(
            session_levels(f, &task.id).await?,
            (json!("medium"), vec![json!("low")])
        );
        Ok(())
    })
    .await
}
