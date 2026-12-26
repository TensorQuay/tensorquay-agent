//! A model that was deleted while tasks use it.
//! - GW-I-612: the gateway starts again: the task's runtime gets its session back, so its sandbox and its watcher stay.
//! - GW-I-613: a person's message is refused with `model_gone` before anything is started or stored; with another model
//!   the same message goes.
//! - GW-I-614: a watcher's wake becomes one turn, and its run asks the relay, which says the model is gone; another
//!   task's message is refused to the agent that sends it.
//! - GW-I-615: a new task and a model change name a model that is gone, or never was: `model_gone`, not `forbidden`.
//! - GW-I-616: a task whose profile set the model may take another one once that model is gone, and only then.
//! - GW-I-617: who uses a model, for administrators, without a task's title or a personal profile's name.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, call};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame, TurnOrigin};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);

fn registry() -> Result<tqa_llm::Registry> {
    let route = |name: &str| {
        format!(
            "[[routes]]\nname='{name}'\nprotocol='openai_chat'\nbase_url='https://models.example/v1'\nmodel='{name}-model'\nauth={{kind='none'}}\n"
        )
    };
    let text: String = ["local", "spare", "other"].map(route).concat();
    Ok(tqa_llm::Registry::from_toml(&text)?)
}

fn at(seq: u64, event: Event) -> Result<ServerFrame> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        event,
    })
}

fn watcher_started() -> Event {
    Event::WatcherStarted {
        watcher: "w1".into(),
        command: "tail -f orders.log".into(),
    }
}

/// A task on `route`, made as a person makes one.
async fn task(f: &Fixture, cookie: &str, route: &str) -> Result<ConversationId> {
    let body = json!({"title": format!("On {route}"), "model_route": route});
    let key = format!("make-{}", uuid::Uuid::now_v7());
    let (status, made) = create(f, cookie, &key, body).await?;
    assert_eq!(status, 201, "{made}");
    Ok(made["id"].as_str().ok_or("id")?.parse()?)
}

async fn create(f: &Fixture, cookie: &str, key: &str, body: Value) -> Result<(u16, Value)> {
    let path = "/api/v1/conversations";
    call(f, Method::POST, path, cookie, (Some(body), Some(key))).await
}

async fn delete(f: &Fixture, admin: &str, route: &str) -> TestResult {
    let path = format!("/api/v1/admin/routes/{route}?version=1");
    let (status, answer) = call(f, Method::DELETE, &path, admin, (None, None)).await?;
    assert_eq!(status, 204, "{answer}");
    Ok(())
}

async fn choose(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    route: &str,
) -> Result<(u16, Value)> {
    let path = format!("/api/v1/conversations/{id}");
    let key = format!("choose-{}", uuid::Uuid::now_v7());
    call(
        f,
        Method::PATCH,
        &path,
        cookie,
        (Some(json!({"route": route})), Some(&key)),
    )
    .await
}

async fn say(f: &Fixture, cookie: &str, id: &ConversationId, key: &str) -> Result<(u16, Value)> {
    let path = format!("/api/v1/conversations/{id}/messages");
    call(
        f,
        Method::POST,
        &path,
        cookie,
        (Some(json!({"text": "Hello"})), Some(key)),
    )
    .await
}

fn code(answer: &(u16, Value)) -> (u16, &str) {
    (
        answer.0,
        answer.1["error"]["code"].as_str().unwrap_or_default(),
    )
}

/// The sandboxes and the messages the gateway keeps for the task.
async fn kept(f: &Fixture, id: &ConversationId) -> Result<(i64, i64)> {
    Ok(sqlx::query_as(
        "SELECT (SELECT count(*) FROM sandbox_instances WHERE conversation_id=$1::uuid), \
         (SELECT count(*) FROM idempotency WHERE conversation_id=$1::uuid AND queued_frame IS NOT NULL)",
    )
    .bind(id.as_str())
    .fetch_one(&f.pool)
    .await?)
}

async fn watchers(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<usize> {
    let path = format!("/api/v1/conversations/{id}/watchers");
    let (status, body) = call(f, Method::GET, &path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{body}");
    Ok(body["watchers"].as_array().ok_or("watchers")?.len())
}

// TEST: GW-I-612
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_612_a_restart_keeps_the_sandbox_and_watcher_of_a_task_without_its_model(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let mut before = Vec::new();
        // The control keeps its model.
        for route in ["spare", "local"] {
            let id = task(f, &cookie, route).await?;
            let mut runtime = f.runtime_for(&id).await?;
            runtime.send_live(&at(1, watcher_started())?).await?;
            f.until_sequence(&id, 1).await?;
            before.push((id, route, runtime.sandbox.clone()));
        }
        delete(f, &cookie, "spare").await?;
        f.restart().await?;
        for (id, route, sandbox) in before {
            // The same sandbox's runtime dials again with its own token, as the real one does.
            let runtime = f
                .runtime_for(&id)
                .await
                .map_err(|error| format!("{route}: the runtime got no session back: {error}"))?;
            assert_eq!(runtime.sandbox, sandbox, "{route}");
            assert_eq!(runtime.config["route"]["name"], route);
            assert_eq!(
                watchers(f, &cookie, &id).await?,
                1,
                "{route}: its watcher runs on"
            );
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-613
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_613_a_message_is_refused_until_another_model_is_chosen(pool: PgPool) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let asleep = task(f, &cookie, "spare").await?;
        let awake = task(f, &cookie, "spare").await?;
        let mut runtime = f.runtime_for(&awake).await?;
        delete(f, &cookie, "spare").await?;
        for (id, sandboxes) in [(&asleep, 0), (&awake, 1)] {
            let answer = say(f, &cookie, id, &format!("say-{id}")).await?;
            assert_eq!(code(&answer), (409, "model_gone"), "{answer:?}");
            assert_eq!(answer.1["error"]["retryable"], false);
            assert_eq!(
                kept(f, id).await?,
                (sandboxes, 0),
                "nothing started, nothing stored"
            );
        }
        assert!(runtime.try_action(QUIET).await?.is_none(), "no turn");
        // Another model, and the same message under the same key goes: the refusal was not its answer.
        for id in [&asleep, &awake] {
            let (status, changed) = choose(f, &cookie, id, "local").await?;
            assert_eq!(status, 200, "{changed}");
            let (status, answer) = say(f, &cookie, id, &format!("say-{id}")).await?;
            assert_eq!(status, 202, "{answer}");
        }
        // The running one hears of its new model first, then takes the message.
        let ClientFrame::SessionUpdate { route, .. } = runtime.action().await? else {
            return Err("expected the new model".into());
        };
        assert_eq!(route.name, "local");
        assert!(matches!(
            runtime.action().await?,
            ClientFrame::UserMessage { .. }
        ));
        Ok(())
    })
    .await
}

// TEST: GW-I-614
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_614_a_wake_still_becomes_a_turn_and_the_relay_says_why_it_ends(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let watched = task(f, &cookie, "spare").await?;
        let sender = task(f, &cookie, "local").await?;
        let mut runtime = f.runtime_for(&watched).await?;
        let _asking = f.runtime_for(&sender).await?;
        delete(f, &cookie, "spare").await?;
        let woke = Event::WatcherWoke {
            watcher: "w1".into(),
            lines: vec!["Alice: are you there?".into()],
            left_out: 0,
            exit: None,
        };
        runtime.send_live(&at(1, woke)?).await?;
        let ClientFrame::UserMessage { text, origin, .. } = runtime.action().await? else {
            return Err("expected the wake as a turn".into());
        };
        assert_eq!(origin.as_deref(), Some(&TurnOrigin::Watcher { watcher: "w1".into() }));
        assert!(text.contains("Alice: are you there?"), "{text}");
        // What its run then asks: 404, which the page reads as "the task's model was removed".
        let token = |id: &ConversationId| f.backend.token(id).ok_or("no token");
        let asked = f
            .client
            .post(f.url("/relay/r/spare/chat/completions"))
            .bearer_auth(token(&watched)?.expose_secret())
            .json(&json!({"model": "spare", "messages": [{"role": "user", "content": "hi"}], "stream": true}))
            .send()
            .await?;
        assert_eq!(asked.status().as_u16(), 404);
        // Another task's agent is told instead, and nothing is kept for the task.
        let before = kept(f, &watched).await?;
        let response = f
            .client
            .post(f.url(&format!("/runtime/tasks/{watched}/messages")))
            .bearer_auth(token(&sender)?.expose_secret())
            .header("Idempotency-Key", "call-1")
            .json(&json!({"text": "Is it ready?", "attachments": []}))
            .send()
            .await?;
        let answer = (response.status().as_u16(), response.json().await?);
        assert_eq!(code(&answer), (409, "model_gone"), "{answer:?}");
        assert_eq!(kept(f, &watched).await?, before);
        Ok(())
    })
    .await
}

// TEST: GW-I-615
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_615_a_new_task_and_a_change_name_a_model_that_is_gone(pool: PgPool) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, cookie) = f.admin().await?;
        let id = task(f, &cookie, "local").await?;
        delete(f, &cookie, "spare").await?;
        for route in ["spare", "never-was"] {
            let body = json!({"title": "Try it", "model_route": route});
            let made = create(f, &cookie, &format!("new-{route}"), body).await?;
            assert_eq!(code(&made), (409, "model_gone"), "{made:?}");
            let changed = choose(f, &cookie, &id, route).await?;
            assert_eq!(code(&changed), (409, "model_gone"), "{changed:?}");
        }
        let path = format!("/api/v1/conversations/{id}");
        let (_, still) = call(f, Method::GET, &path, &cookie, (None, None)).await?;
        assert_eq!(still["model_route"], "local");
        // Someone else's task stays refused as one: whose it is comes first.
        let (_, stranger) = f.member("other@example.invalid").await?;
        let foreign = choose(f, &stranger, &id, "local").await?;
        assert_eq!(code(&foreign), (403, "forbidden"), "{foreign:?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-616
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_616_a_profile_holds_its_task_to_a_model_only_while_it_exists(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, Some(registry()?), "", async |f| {
        let (_, admin) = f.admin().await?;
        let (_, cookie) = f.member("owner@example.invalid").await?;
        let body =
            json!({"name": "night-watch", "display_name": "Night watch", "model_route": "spare"});
        let (status, profile) = call(
            f,
            Method::POST,
            "/api/v1/profiles",
            &cookie,
            (Some(body), None),
        )
        .await?;
        assert_eq!(status, 201, "{profile}");
        let body = json!({"title": "Watch", "profile": profile["id"]});
        let (status, made) = create(f, &cookie, "make", body).await?;
        assert_eq!(status, 201, "{made}");
        let id: ConversationId = made["id"].as_str().ok_or("id")?.parse()?;
        let sets = |task: &Value| {
            task["profile"]["sets"]
                .as_array()
                .is_some_and(|fields| fields.contains(&json!("model_route")))
        };
        assert!(sets(&made), "{made}");
        let held = choose(f, &cookie, &id, "local").await?;
        assert_eq!(code(&held), (422, "set_by_profile"), "{held:?}");

        delete(f, &admin, "spare").await?;
        let path = format!("/api/v1/conversations/{id}");
        let (_, freed) = call(f, Method::GET, &path, &cookie, (None, None)).await?;
        assert!(!sets(&freed), "the page may offer the models: {freed}");
        for route in ["local", "other"] {
            let (status, changed) = choose(f, &cookie, &id, route).await?;
            assert_eq!(
                (status, &changed["model_route"]),
                (200, &json!(route)),
                "{changed}"
            );
        }
        let (status, answer) = say(f, &cookie, &id, "say").await?;
        assert_eq!(status, 202, "{answer}");
        Ok(())
    })
    .await
}

// TEST: GW-I-617
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_617_who_uses_a_model_without_a_private_name(pool: PgPool) -> TestResult {
    let teams = "[agent_teams]\nenabled = true\nmember_route = 'spare'\n";
    support::run_configured(pool, Some(registry()?), teams, async |f| {
        let (_, admin) = f.admin().await?;
        let (_, member) = f.member("owner@example.invalid").await?;
        let watching = task(f, &member, "spare").await?;
        let old = task(f, &member, "spare").await?;
        let gone = task(f, &admin, "spare").await?;
        task(f, &admin, "local").await?;
        let mut runtime = f.runtime_for(&watching).await?;
        runtime.send_live(&at(1, watcher_started())?).await?;
        f.until_sequence(&watching, 1).await?;
        sqlx::query("UPDATE conversations SET last_activity_at=CURRENT_TIMESTAMP-interval '8 days' WHERE id=$1::uuid")
            .bind(old.as_str())
            .execute(&f.pool)
            .await?;
        let path = format!("/api/v1/conversations/{gone}");
        assert_eq!(call(f, Method::DELETE, &path, &admin, (None, None)).await?.0, 204);
        for (cookie, name, shown, shared) in [
            (&admin, "reviewer", "Reviewer", true),
            (&member, "secret-plan", "Secret plan", false),
        ] {
            let mut body = json!({"name": name, "display_name": shown, "model_route": "spare"});
            if shared {
                body["shared"] = json!(true);
            }
            let (status, answer) =
                call(f, Method::POST, "/api/v1/profiles", cookie, (Some(body), None)).await?;
            assert_eq!(status, 201, "{answer}");
        }
        let uses = |name: &str| format!("/api/v1/admin/routes/{name}/uses");
        let (status, answer) =
            call(f, Method::GET, &uses("spare"), &admin, (None, None)).await?;
        assert_eq!(
            (status, answer),
            (200, json!({"conversations": 2, "recent_conversations": 1, "watching": 1,
                         "profiles": ["Reviewer"], "personal_profiles": 1, "helpers": true}))
        );
        let (_, unused) = call(f, Method::GET, &uses("other"), &admin, (None, None)).await?;
        assert_eq!(
            unused,
            json!({"conversations": 0, "recent_conversations": 0, "watching": 0,
                   "profiles": [], "personal_profiles": 0, "helpers": false})
        );
        assert_eq!(call(f, Method::GET, &uses("spare"), &member, (None, None)).await?.0, 403);
        assert_eq!(call(f, Method::GET, &uses("never-was"), &admin, (None, None)).await?.0, 404);
        Ok(())
    })
    .await
}
