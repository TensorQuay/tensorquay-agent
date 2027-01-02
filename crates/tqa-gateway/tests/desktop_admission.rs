//! ADR-0039 slice 2: the Desktop in admission and in its run limits.
//! - GW-I-670 to 673: Desktop waits across the task stream, team and lead; one release, a non-Desktop profile and
//!   the lead spending the helpers' share before they start.
//! - GW-I-759: a helper that has its place but no turn yet says that it starts, not that it waits for a slot.
//! - GW-I-758: before the first admission pass has said what a task waits for, a Desktop wait is told as one already.
//! - GW-I-224: with `desktop.max_sessions` at 1 and a desktop sandbox live, another desktop task waits queued with the
//!   reason `desktop_sessions` while a task on another environment still starts; it starts once the cap rises, and
//!   once the live Desktop idles out. A Desktop whose run-end reset this gateway hasn't seen isn't retired for it: a
//!   sign-in may be in its browser (GW-I-305 has it give way once its profile is known empty). A desktop task's
//!   `session.config` carries 500 steps, another task's the install's own.
//! - GW-I-228: a desktop task's `session.config` carries the `computer` tool's caps (200 screenshots and 1,000 actions
//!   by default), another task's none; an administrator's change reaches the next session.
#[path = "support/fixture.rs"]
mod support;

use std::sync::atomic::Ordering;

use reqwest::Method;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tqa_types::{ConversationId, QueueReason, SandboxState};
use uuid::Uuid;

/// A Desktop template, and `conversation` bound to it.
async fn desktop(f: &Fixture, conversation: &ConversationId) -> TestResult {
    sqlx::query("INSERT INTO templates (name,display_name,image,capabilities,is_default,version,last_set_by) VALUES ('desktop','Desktop',$1,'{shell,browser,desktop}',false,1,'admin') ON CONFLICT (name) DO NOTHING")
        .bind(format!("sha256:{}", "4".repeat(64)))
        .execute(&f.pool)
        .await?;
    sqlx::query("UPDATE conversations SET template='desktop' WHERE id=$1")
        .bind(Uuid::parse_str(conversation.as_str())?)
        .execute(&f.pool)
        .await?;
    Ok(())
}

async fn message(f: &Fixture, id: &ConversationId, cookie: &str, key: &str) -> TestResult {
    let accepted = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(key),
            &json!({"text":"work"}),
        )
        .await?;
    assert_eq!(accepted.status(), 202);
    Ok(())
}

async fn until(condition: impl Fn() -> bool) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while !condition() {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    Ok(())
}

/// Wait for both independent copies to reach admission. A successful start alone does not mean they are queued.
async fn queued_helpers(f: &Fixture, lead_id: &ConversationId) -> TestResult {
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        let queued: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agent_team_members m JOIN agent_teams t ON t.id = m.team_id \
             JOIN idempotency i ON i.conversation_id = m.conversation_id \
             WHERE t.lead_conversation = $1 AND m.state = 'queued' AND i.execution_status = 'queued' \
             AND i.key = 'team-start:' || m.conversation_id::text",
        )
        .bind(Uuid::parse_str(lead_id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        if queued == 2 {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!("expected two queued helpers, found {queued}").into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// The lead and an unrelated idle task each hold one Desktop, leaving two free slots.
async fn pressure<F>(pool: PgPool, registry: Option<tqa_llm::Registry>, check: F) -> TestResult
where
    F: AsyncFnOnce(&Fixture, &str, &ConversationId, &ConversationId) -> TestResult,
{
    let config = "[agent_teams]\nenabled=true\ntoken_budget=44\n[admission]\nslots=4\nper_user=4\n\
                  [desktop]\nmax_sessions=2\n\
                  [[templates]]\nname='workstation'\ndisplay_name='Workstation'\n\
                  image='sha256:1111111111111111111111111111111111111111111111111111111111111111'\n\
                  capabilities=['shell']\ndefault=true\n\
                  [[templates]]\nname='desktop'\ndisplay_name='Desktop'\n\
                  image='sha256:4444444444444444444444444444444444444444444444444444444444444444'\n\
                  capabilities=['shell','browser','desktop']\n";
    Box::pin(support::run_configured(pool, registry, config, async |f| {
        let (user, cookie) = f.admin().await?;
        let other = f.conversation(user.id).await?;
        desktop(f, &other.id).await?;
        let _other = f.runtime(&other).await?;
        let lead_task = f.conversation(user.id).await?;
        desktop(f, &lead_task.id).await?;
        let _lead = f.runtime(&lead_task).await?;
        f.gateway
            .events()
            .append(&lead_task.id, support::started(1, "r-1")?)
            .await?;
        check(f, &cookie, &lead_task.id, &other.id).await
    }))
    .await
}

async fn helper(
    f: &Fixture,
    lead_id: &ConversationId,
    key: &str,
    role: &str,
    profile: Option<&str>,
) -> Result<ConversationId, Box<dyn std::error::Error>> {
    let token = f.backend.token(lead_id).ok_or("lead runtime")?;
    let request = f
        .client
        .post(f.url("/runtime/teams/members"))
        .bearer_auth(token.expose_secret())
        .header("idempotency-key", key)
        .header("x-tqa-run-id", "r-1")
        .json(
            &json!({"role": role, "workspace": "own_copy", "profile": profile, "brief": {
                "objective": "Check the draft.", "output": "Notes.", "boundaries": "Read only."
            }}),
        );
    let (status, body) = support::send_retrying(request).await?;
    assert_eq!(status, 201, "{body}");
    Ok(body["member"]["conversation"]
        .as_str()
        .ok_or("id")?
        .parse()?)
}

async fn pair(
    f: &Fixture,
    lead_id: &ConversationId,
) -> Result<[ConversationId; 2], Box<dyn std::error::Error>> {
    let editor = helper(f, lead_id, "r-1:c-1", "editor", None).await?;
    let reviewer = helper(f, lead_id, "r-1:c-2", "reviewer", None).await?;
    queued_helpers(f, lead_id).await?;
    f.gateway.sandboxes().admission_pass_now().await?;
    Ok([editor, reviewer])
}

async fn release(f: &Fixture, cookie: &str, other: &ConversationId) -> TestResult {
    let stop = format!("/api/v1/admin/sandboxes/{other}/stop");
    let (status, body) = call(f, Method::POST, &stop, cookie, (None, Some("free-desktop"))).await?;
    assert_eq!(status, 202, "{body}");
    f.until_released(other).await?;
    f.gateway.sandboxes().admission_pass_now().await?;
    Ok(())
}

// TEST: GW-I-670
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_670_two_helpers_wait_for_desktops_not_slots(pool: PgPool) -> TestResult {
    pressure(pool, None, async |f, cookie, lead_id, _| {
        pair(f, lead_id).await?;
        let token = f.backend.token(lead_id).ok_or("lead runtime")?;
        let path = format!("/api/v1/conversations/{lead_id}/team");
        let response = f.get(&path, cookie).await?;
        assert_eq!(response.status(), 200);
        let team: Value = response.json().await?;
        let helpers = team["helpers"].as_array().ok_or("helpers")?;
        assert_eq!(helpers.len(), 2);
        for helper in helpers {
            let id: ConversationId = helper["conversation"].as_str().ok_or("id")?.parse()?;
            let stream = f.stream(&id, cookie, 0).await?;
            assert_eq!(stream.initial, SandboxState::Queued);
            assert_eq!(stream.initial_reason, Some(QueueReason::DesktopSessions));
            assert!(f.backend.created(&id).is_none());
            assert_eq!(helper["tokens"], 0);
            assert_eq!(helper["state"], "queued");
            assert!(helper["position"].is_null());
            assert_eq!(helper["reason"], "desktop_sessions", "{helper}");
            let name = helper["name"].as_str().ok_or("name")?;
            let transcript: Value = f
                .client
                .get(f.url(&format!("/runtime/teams/members/{name}/transcript")))
                .bearer_auth(token.expose_secret())
                .header("x-tqa-run-id", "r-1")
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(transcript["now"]["reason"], helper["reason"]);
            assert!(transcript["now"]["position"].is_null());
            let task: Value = f
                .get(&format!("/api/v1/conversations/{id}"), cookie)
                .await?
                .json()
                .await?;
            assert_eq!(task["team"]["workspace"], "own_copy");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-671
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_671_one_free_desktop_starts_only_the_first_waiter(pool: PgPool) -> TestResult {
    pressure(pool, None, async |f, cookie, lead_id, other| {
        let mut ids = pair(f, lead_id).await?;
        // The two copies may have finished in either order.
        if f.stream(&ids[0], cookie, 0).await?.initial_queue == Some(1) {
            ids.swap(0, 1);
        }
        let [first, second] = ids;
        assert_eq!(f.stream(&first, cookie, 0).await?.initial_queue, Some(0));
        assert_eq!(f.stream(&second, cookie, 0).await?.initial_queue, Some(1));
        release(f, cookie, other).await?;
        until(|| f.backend.created(&first).is_some()).await?;
        assert!(f.backend.created(&second).is_none());
        let stream = f.stream(&second, cookie, 0).await?;
        assert_eq!(stream.initial_reason, Some(QueueReason::DesktopSessions));
        assert_eq!(stream.initial_queue, Some(0));
        // The team still sees the same wait as the task, not the position in a different queue.
        let team: Value = f
            .get(&format!("/api/v1/conversations/{lead_id}/team"), cookie)
            .await?
            .json()
            .await?;
        let remaining = team["helpers"]
            .as_array()
            .ok_or("helpers")?
            .iter()
            .find(|member| member["conversation"] == second.as_str())
            .ok_or("second helper")?;
        assert_eq!(remaining["reason"], "desktop_sessions");
        assert!(remaining["position"].is_null());
        Ok(())
    })
    .await
}

// TEST: GW-I-672
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_672_a_workstation_profile_needs_no_desktop(pool: PgPool) -> TestResult {
    pressure(pool, None, async |f, cookie, lead_id, _| {
        let profile = json!({"name":"reader", "display_name":"Reader", "template":"workstation"});
        let (status, body) = call(
            f,
            Method::POST,
            "/api/v1/profiles",
            cookie,
            (Some(profile), None),
        )
        .await?;
        assert_eq!(status, 201, "{body}");
        let id = helper(f, lead_id, "r-1:c-1", "editor", Some("reader")).await?;
        until(|| f.backend.created(&id).is_some()).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        // A different environment doesn't change whose files the helper works on.
        let task: Value = f
            .get(&format!("/api/v1/conversations/{id}"), cookie)
            .await?
            .json()
            .await?;
        assert_eq!(task["team"]["workspace"], "own_copy");
        Ok(())
    })
    .await
}

// TEST: GW-I-759
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_759_a_helper_that_has_its_place_says_that_it_starts(pool: PgPool) -> TestResult {
    pressure(pool, None, async |f, cookie, lead_id, other| {
        let mut ids = pair(f, lead_id).await?;
        if f.stream(&ids[0], cookie, 0).await?.initial_queue == Some(1) {
            ids.swap(0, 1);
        }
        let [first, second] = ids;
        release(f, cookie, other).await?;
        // Its environment is made, but no program has connected in it yet: it is out of the line and has no turn.
        until(|| f.backend.created(&first).is_some()).await?;
        let token = f.backend.token(lead_id).ok_or("lead runtime")?;
        let team: Value = f
            .get(&format!("/api/v1/conversations/{lead_id}/team"), cookie)
            .await?
            .json()
            .await?;
        for (id, reason) in [(&first, "starting"), (&second, "desktop_sessions")] {
            let helper = team["helpers"]
                .as_array()
                .ok_or("helpers")?
                .iter()
                .find(|member| member["conversation"] == id.as_str())
                .ok_or("helper")?;
            assert_eq!(helper["state"], "queued", "{helper}");
            assert_eq!(helper["reason"], reason, "{helper}");
            assert!(helper["position"].is_null(), "{helper}");
            let name = helper["name"].as_str().ok_or("name")?;
            let transcript: Value = f
                .client
                .get(f.url(&format!("/runtime/teams/members/{name}/transcript")))
                .bearer_auth(token.expose_secret())
                .header("x-tqa-run-id", "r-1")
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(transcript["now"]["reason"], reason, "{transcript}");
        }
        let contract = include_str!("../openapi.json");
        assert_eq!(
            contract.matches("starting once it has its place").count(),
            2
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-673
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_673_the_lead_spends_the_helpers_share_while_they_wait(pool: PgPool) -> TestResult {
    use tqa_testkit::{FakeModelServer, Script, Scripted};
    let script = Script::new(vec![
        Scripted::Text("done".into()),
        Scripted::Usage(tqa_llm::Usage {
            prompt_tokens: 30,
            completion_tokens: 10,
            cached_tokens: None,
            reasoning_tokens: None,
        }),
    ]);
    let model =
        FakeModelServer::start(vec![script], std::sync::Arc::new(tqa_llm::TokioSleeper)).await?;
    let registry = tqa_llm::Registry::from_toml(&format!(
        "[[routes]]\nname='local'\nprotocol='openai_chat'\nbase_url='{}'\nmodel='pinned-model'\nauth={{kind='bearer'}}\nkey_ref='secrets/local'\nstream_usage=true",
        model.base_url()
    ))?;
    let result = pressure(pool, Some(registry), async |f, cookie, lead_id, other| {
        let ids = pair(f, lead_id).await?;
        // The lead's one 40-token answer crosses 90% of the team's 44 tokens, but not 100%.
        let secret = secrecy::SecretString::from(format!("synthetic-provider-{}", Uuid::now_v7()));
        f.gateway
            .secret_store()
            .put(&"secrets/local".parse()?, secret)
            .await?;
        let token = f.backend.token(lead_id).ok_or("lead runtime")?;
        f.client
            .post(f.url("/relay/r/local/chat/completions"))
            .bearer_auth(token.expose_secret())
            .json(&json!({"model":"m","messages":[{"role":"user","content":"hi"}],"stream":true}))
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        let reports = hand_backs(f, lead_id).await?;
        release(f, cookie, other).await?;
        let team: Value = f
            .get(&format!("/api/v1/conversations/{lead_id}/team"), cookie)
            .await?
            .json()
            .await?;
        assert_eq!(team["state"], "running", "{team}");
        assert_eq!(team["budget"]["spent"], 40);
        for helper in team["helpers"].as_array().ok_or("helpers")? {
            assert_eq!(helper["state"], "stopped");
            assert_eq!(helper["tokens"], 0);
        }
        assert_eq!(reports.len(), 2);
        for id in ids {
            assert!(f.backend.created(&id).is_none());
            let (_, text) = reports
                .iter()
                .find(|(author, _)| author == id.as_str())
                .ok_or("hand-back")?;
            assert!(
                text.contains("hadn't started")
                    && text.contains("budget")
                    && text.contains("Desktop"),
                "{text}"
            );
        }
        Ok(())
    })
    .await;
    model.shutdown().await?;
    result
}

async fn hand_backs(
    f: &Fixture,
    lead_id: &ConversationId,
) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        let rows = sqlx::query_as(
            "SELECT m.author_id, m.body->>'text' FROM channel_messages m \
            JOIN agent_teams t ON t.channel_id = m.channel_id WHERE t.lead_conversation = $1 \
            AND m.type = 'report' AND m.author_kind = 'gateway'",
        )
        .bind(Uuid::parse_str(lead_id.as_str())?)
        .fetch_all(&f.pool)
        .await?;
        if rows.len() >= 2 || tokio::time::Instant::now() >= deadline {
            return Ok(rows);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

// TEST: GW-I-224
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_224_a_desktop_past_the_cap_waits_for_a_free_desktop(pool: PgPool) -> TestResult {
    support::run_configured(
        pool,
        None,
        "[admission]\nslots=4\nper_user=4\n[desktop]\nmax_sessions=1",
        async |f| {
            let (user, cookie) = f.admin().await?;
            let first = f.conversation(user.id).await?;
            desktop(f, &first.id).await?;
            let _first = f.runtime(&first).await?;
            let second = f.conversation(user.id).await?;
            desktop(f, &second.id).await?;
            message(f, &second.id, &cookie, "second").await?;
            let plain = f.conversation(user.id).await?;
            message(f, &plain.id, &cookie, "plain").await?;
            f.gateway.sandboxes().admission_pass_now().await?;
            let stream = f.stream(&second.id, &cookie, 0).await?;
            assert_eq!(
                (stream.initial, stream.initial_reason),
                (SandboxState::Queued, Some(QueueReason::DesktopSessions))
            );
            // Another environment isn't held back by the Desktop's cap.
            until(|| f.backend.created(&plain.id).is_some()).await?;
            assert!(f.backend.created(&second.id).is_none());
            // The cap raised: the second Desktop starts on the next pass.
            let (status, body) = call(
                f,
                Method::PUT,
                "/api/v1/admin/limits/desktop.max_sessions",
                &cookie,
                (Some(json!({"value": 2, "version": 1})), None),
            )
            .await?;
            assert_eq!(status, 200, "{body}");
            f.gateway.sandboxes().admission_pass_now().await?;
            until(|| f.backend.created(&second.id).is_some()).await
        },
    )
    .await
}

// TEST: GW-I-758
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_758_a_desktop_wait_is_told_before_the_first_pass_has_said_it(
    pool: PgPool,
) -> TestResult {
    support::run_configured(
        pool,
        None,
        "[admission]\nslots=2\nper_user=2\n[desktop]\nmax_sessions=1",
        async |f| {
            let (user, cookie) = f.admin().await?;
            // Somebody else has the one Desktop, and the other place too, so the plain task waits for a place.
            let (other, _) = f.member("other@example.invalid").await?;
            let first = f.conversation(other.id).await?;
            desktop(f, &first.id).await?;
            let _first = f.runtime(&first).await?;
            let _other = f.runtime(&f.conversation(other.id).await?).await?;
            // No pass says anything from here on: it has read the line and waits.
            let hold = f.gateway.sandboxes().hold_next_pass();
            let [second, third, plain] = [
                f.conversation(user.id).await?,
                f.conversation(user.id).await?,
                f.conversation(user.id).await?,
            ];
            desktop(f, &second.id).await?;
            desktop(f, &third.id).await?;
            message(f, &second.id, &cookie, "second").await?;
            message(f, &plain.id, &cookie, "plain").await?;
            message(f, &third.id, &cookie, "third").await?;
            tokio::time::timeout(support::liveness(), hold.reached()).await?;
            let mut told = Vec::new();
            for task in [&second, &plain, &third] {
                let stream = f.stream(&task.id, &cookie, 0).await?;
                told.push((stream.initial, stream.initial_reason, stream.initial_queue));
            }
            hold.release();
            // The third stands behind one Desktop, not behind the plain task between them.
            assert_eq!(
                told,
                [
                    (
                        SandboxState::Queued,
                        Some(QueueReason::DesktopSessions),
                        Some(0)
                    ),
                    (SandboxState::Queued, Some(QueueReason::Slot), Some(1)),
                    (
                        SandboxState::Queued,
                        Some(QueueReason::DesktopSessions),
                        Some(1)
                    ),
                ]
            );
            Ok(())
        },
    )
    .await
}

// TEST: GW-I-224
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_224_a_waiting_desktop_starts_once_another_desktop_ends(pool: PgPool) -> TestResult {
    support::run_configured(
        pool,
        None,
        "[admission]\nslots=4\nper_user=4\n[desktop]\nmax_sessions=1",
        async |f| {
            let (user, cookie) = f.admin().await?;
            let first = f.conversation(user.id).await?;
            desktop(f, &first.id).await?;
            let _first = f.runtime(&first).await?;
            let second = f.conversation(user.id).await?;
            desktop(f, &second.id).await?;
            message(f, &second.id, &cookie, "second").await?;
            // An idle Desktop whose run-end reset this gateway hasn't seen isn't retired for the waiter: a sign-in may be
            // in its browser (ADR-0039 §10, amended 17 Oct 2026; GW-I-305).
            f.gateway.sandboxes().admission_pass_now().await?;
            f.gateway.sandboxes().admission_pass_now().await?;
            assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
            assert!(f.backend.created(&second.id).is_none());
            // The first Desktop idles out: its sandbox ends, and the waiter starts on the next pass.
            let held = Uuid::parse_str(first.id.as_str())?;
            f.clock.freeze();
            tokio::time::timeout(support::liveness(), async {
                loop {
                    let live: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM sandbox_instances WHERE conversation_id=$1",
                    )
                    .bind(held)
                    .fetch_one(&f.pool)
                    .await?;
                    if live == 0 {
                        return Ok::<(), Box<dyn std::error::Error>>(());
                    }
                    f.clock.advance(std::time::Duration::from_mins(10));
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            })
            .await??;
            f.gateway.sandboxes().admission_pass_now().await?;
            until(|| f.backend.created(&second.id).is_some()).await
        },
    )
    .await
}

// TEST: GW-I-224
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_224_a_desktop_task_gets_500_steps(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, _) = f.admin().await?;
        let plain = f.conversation(user.id).await?;
        let runtime = f.runtime(&plain).await?;
        assert_eq!(runtime.config["limits"]["max_steps"], json!(100));
        let on_desktop = f.conversation(user.id).await?;
        desktop(f, &on_desktop.id).await?;
        let runtime = f.runtime(&on_desktop).await?;
        assert_eq!(runtime.config["limits"]["max_steps"], json!(500));
        Ok(())
    })
    .await
}

// TEST: GW-I-228
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_228_a_desktop_session_carries_the_computer_caps(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (user, cookie) = f.admin().await?;
        let plain = f.conversation(user.id).await?;
        let runtime = f.runtime(&plain).await?;
        assert!(
            runtime
                .config
                .get("computer_limits")
                .is_none_or(serde_json::Value::is_null)
        );
        let on_desktop = f.conversation(user.id).await?;
        desktop(f, &on_desktop.id).await?;
        let runtime = f.runtime(&on_desktop).await?;
        assert_eq!(
            runtime.config["computer_limits"],
            json!({"max_screenshots_per_run": 200, "max_actions_per_run": 1000})
        );
        let (status, body) = call(
            f,
            Method::PUT,
            "/api/v1/admin/limits/computer.max_actions_per_run",
            &cookie,
            (Some(json!({"value": 50, "version": 1})), None),
        )
        .await?;
        assert_eq!(status, 200, "{body}");
        let next = f.conversation(user.id).await?;
        desktop(f, &next.id).await?;
        let runtime = f.runtime(&next).await?;
        assert_eq!(
            runtime.config["computer_limits"],
            json!({"max_screenshots_per_run": 200, "max_actions_per_run": 50})
        );
        Ok(())
    })
    .await
}
