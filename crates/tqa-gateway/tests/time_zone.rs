//! The person's time zone: their browser sends it with a message, the gateway keeps it (GW-I-570), and every sandbox of
//! their tasks starts in it (GW-I-571), so an agent knows what day it is where they are.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;
use channel_agent::{Agent, channel, post, text};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tqa_types::ConversationId;
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

async fn kept(f: &Fixture, person: Uuid) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT time_zone FROM users WHERE id = $1")
            .bind(person)
            .fetch_one(&f.pool)
            .await?,
    )
}

/// Posts `body` as a message to `id` and gives the status.
async fn send(f: &Fixture, cookie: &str, id: &ConversationId, body: &Value) -> Result<u16> {
    let key = Uuid::now_v7().to_string();
    let path = format!("/api/v1/conversations/{id}/messages");
    Ok(f.action(&path, cookie, Some(&key), body)
        .await?
        .status()
        .as_u16())
}

// TEST: GW-I-570
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_570_a_messages_time_zone_is_kept_on_its_person(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (other, _) = f.member("other@example.com").await?;
        let id = f.conversation(owner.id).await?.id;
        // None sent: none kept.
        assert_eq!(send(f, &cookie, &id, &json!({"text": "one"})).await?, 202);
        assert_eq!(kept(f, owner.id).await?, None);
        // Sent, then changed (they travelled), then not sent: kept as it was.
        for (body, expected) in [
            (
                json!({"text": "two", "time_zone": "Asia/Singapore"}),
                "Asia/Singapore",
            ),
            (
                json!({"text": "three", "time_zone": "America/Argentina/Buenos_Aires"}),
                "America/Argentina/Buenos_Aires",
            ),
            // Chrome's old name for India's zone, by the one the sandboxes have.
            (
                json!({"text": "old name", "time_zone": "Asia/Calcutta"}),
                "Asia/Kolkata",
            ),
            (json!({"text": "four"}), "Asia/Kolkata"),
            (json!({"text": "five", "time_zone": null}), "Asia/Kolkata"),
        ] {
            assert_eq!(send(f, &cookie, &id, &body).await?, 202, "{body}");
            assert_eq!(
                kept(f, owner.id).await?.as_deref(),
                Some(expected),
                "{body}"
            );
        }
        // Nothing that isn't a zone's name: refused, the message not taken and the zone as it was.
        let long = "A".repeat(65);
        let before: i64 = sqlx::query_scalar("SELECT count(*) FROM idempotency")
            .fetch_one(&f.pool)
            .await?;
        for zone in [
            "",
            "/etc/localtime",
            "../etc/passwd",
            ":Asia/Singapore",
            "Asia/Singapore\n",
            "A/b/c/d",
            long.as_str(),
        ] {
            assert_eq!(
                send(f, &cookie, &id, &json!({"text": "six", "time_zone": zone})).await?,
                400,
                "{zone:?}"
            );
        }
        assert_eq!(kept(f, owner.id).await?.as_deref(), Some("Asia/Kolkata"));
        let after: i64 = sqlx::query_scalar("SELECT count(*) FROM idempotency")
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(after, before);
        assert_eq!(kept(f, other.id).await?, None);
        Ok(())
    }))
    .await
}

// TEST: GW-I-571
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_571_a_sandbox_starts_in_its_tasks_owners_zone(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (admin, admin_cookie) = f.admin().await?;
        let (_, first_cookie) = f.member("first@example.com").await?;
        let (second, second_cookie) = f.member("second@example.com").await?;
        // The task's very first message already counts for the sandbox it starts.
        let (_, made) = call(
            f,
            Method::POST,
            "/api/v1/conversations",
            &first_cookie,
            (
                Some(json!({"title": "First", "model_route": "local"})),
                Some("first"),
            ),
        )
        .await?;
        let id: ConversationId = made["id"].as_str().ok_or("no id")?.parse()?;
        assert_eq!(
            send(
                f,
                &first_cookie,
                &id,
                &json!({"text": "hi", "time_zone": "Asia/Singapore"})
            )
            .await?,
            202
        );
        f.started_sandbox_token(&id).await?;
        assert_eq!(f.backend.variable(&id, "TZ"), Some("Asia/Singapore".into()));

        // Another person's task in that person's workspace goes by its own person's zone, not the workspace owner's.
        let (_, files) = call(
            f,
            Method::POST,
            "/api/v1/workspaces",
            &first_cookie,
            (Some(json!({"name": "Shared files"})), None),
        )
        .await?;
        let workspace = files["id"].as_str().ok_or("no workspace")?.to_owned();
        let (status, shared) = call(
            f,
            Method::PUT,
            &format!("/api/v1/workspaces/{workspace}/shares/{}", second.id),
            &first_cookie,
            (Some(json!({"access": "write"})), None),
        )
        .await?;
        assert_eq!(status, 200, "{shared}");
        let (_, theirs) = call(
            f,
            Method::POST,
            "/api/v1/conversations",
            &second_cookie,
            (
                Some(json!({"title": "Second", "model_route": "local", "workspace_id": workspace})),
                Some("second"),
            ),
        )
        .await?;
        let other: ConversationId = theirs["id"].as_str().ok_or("no id")?.parse()?;
        assert_eq!(
            send(
                f,
                &second_cookie,
                &other,
                &json!({"text": "hi", "time_zone": "America/New_York"})
            )
            .await?,
            202
        );
        f.started_sandbox_token(&other).await?;
        assert_eq!(
            f.backend.variable(&other, "TZ"),
            Some("America/New_York".into())
        );

        // Nobody's zone known: no variable, so the sandbox goes by UTC.
        let plain = f.conversation(admin.id).await?.id;
        assert_eq!(
            send(f, &admin_cookie, &plain, &json!({"text": "hi"})).await?,
            202
        );
        f.started_sandbox_token(&plain).await?;
        assert!(f.backend.created(&plain).is_some());
        assert_eq!(f.backend.variable(&plain, "TZ"), None);
        Ok(())
    }))
    .await
}

// TEST: GW-I-571
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_571_a_channels_wake_starts_the_agent_in_its_owners_zone(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        sqlx::query("UPDATE users SET time_zone = 'Asia/Singapore' WHERE id = $1")
            .bind(owner.id)
            .execute(&f.pool)
            .await?;
        let mut agent = Agent::new(f, owner.id, "Analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&agent, "member")]).await?;
        post(f, &cookie, &id, text("What day is it?"), None).await?;
        agent.woken(f, &id, 0).await?;
        assert_eq!(
            f.backend.variable(&agent.id, "TZ"),
            Some("Asia/Singapore".into())
        );
        Ok(())
    }))
    .await
}
