//! GW-I-431 to GW-I-434 (ADR-0043): a forgotten password is reset with a one-time link that an administrator, or the
//! host, makes for an existing account. Only the token's SHA-256 is stored; the link is answered once and never listed,
//! logged or audited.
#[path = "support/log_capture.rs"]
mod log_capture;
#[path = "support/fixture.rs"]
mod support;

use reqwest::{Method, Response};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// One global subscriber for the whole test process, installed once, so every log line of the gateway is captured.
fn capture_logs() -> Result<log_capture::Capture> {
    static CAPTURE: std::sync::OnceLock<Option<log_capture::Capture>> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = log_capture::Capture::default();
            let subscriber = tracing_subscriber::fmt()
                .with_writer(capture.clone())
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .ok()
                .map(|()| capture)
        })
        .clone()
        .ok_or_else(|| "another global tracing subscriber was already set".into())
}

/// A cookie-session request with the exact Origin, as the web sends it.
fn session(f: &Fixture, method: Method, path: &str, cookie: &str) -> reqwest::RequestBuilder {
    f.client
        .request(method, f.url(path))
        .header("origin", f.origin())
        .header("cookie", cookie)
}

async fn error(response: Response) -> Result<(u16, String)> {
    let status = response.status().as_u16();
    let body: Value = response.json().await?;
    Ok((
        status,
        body["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    ))
}

fn reset_path(id: impl std::fmt::Display) -> String {
    format!("/api/v1/users/{id}/password-reset")
}

/// An administrator's new link for `id`: the answer, and the token at the end of its link.
async fn make_link(f: &Fixture, cookie: &str, id: uuid::Uuid) -> Result<(Value, String)> {
    let response = session(f, Method::POST, &reset_path(id), cookie)
        .send()
        .await?;
    assert_eq!(response.status(), 201);
    let made: Value = response.json().await?;
    let link = made["link"].as_str().ok_or("no link")?;
    let origin = f.config().public_origin().as_str().trim_end_matches('/');
    let token = link
        .strip_prefix(&format!("{origin}/reset/"))
        .ok_or_else(|| format!("the link isn't the public origin's reset page: {link}"))?;
    Ok((made.clone(), token.to_owned()))
}

/// Live links of the person `id` (neither used nor revoked).
async fn live_links(f: &Fixture, id: uuid::Uuid) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM password_resets WHERE user_id = $1 AND used_at IS NULL AND revoked_at IS NULL",
    )
    .bind(id)
    .fetch_one(&f.pool)
    .await?)
}

/// The users list's row for `id`.
async fn listed(f: &Fixture, cookie: &str, id: uuid::Uuid) -> Result<(Value, String)> {
    let text = session(f, Method::GET, "/api/v1/users", cookie)
        .send()
        .await?
        .text()
        .await?;
    let body: Value = serde_json::from_str(&text)?;
    let row = body["items"]
        .as_array()
        .ok_or("no items")?
        .iter()
        .find(|row| row["id"] == id.to_string())
        .cloned()
        .ok_or("the person isn't listed")?;
    Ok((row, text))
}

/// The audit rows about the account `id`: actor kind, actor, item and action.
async fn account_audit(
    f: &Fixture,
    id: uuid::Uuid,
) -> Result<Vec<(String, Option<uuid::Uuid>, String, String)>> {
    Ok(sqlx::query_as(
        "SELECT actor_kind, actor_user_id, item, action FROM admin_audit WHERE area = 'account' AND item = $1 \
         ORDER BY at, id",
    )
    .bind(id.to_string())
    .fetch_all(&f.pool)
    .await?)
}

/// Whether any audit row or any stored reset row holds `token` as text.
async fn token_stored(f: &Fixture, token: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM admin_audit WHERE position($1 in item) > 0 OR position($1 in coalesce(detail, '')) > 0) \
         OR EXISTS(SELECT 1 FROM password_resets WHERE position(convert_to($1, 'UTF8') in token_hash) > 0)",
    )
    .bind(token)
    .fetch_one(&f.pool)
    .await?)
}

// TEST: GW-I-431
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_431_an_administrator_makes_a_reset_link(pool: PgPool) -> TestResult {
    let logs = capture_logs()?;
    support::run(pool, async |f| {
        let (admin, cookie) = f.admin().await?;
        let (_, member_cookie) = f.member("member@example.invalid").await?;
        let (ana, _) = f.member("ana@example.invalid").await?;
        let (off, _) = f.member("off@example.invalid").await?;
        sqlx::query("UPDATE users SET disabled_at = CURRENT_TIMESTAMP WHERE id = $1")
            .bind(off.id)
            .execute(&f.pool)
            .await?;
        // Only an administrator, only for another enabled account.
        let by_member = session(f, Method::POST, &reset_path(ana.id), &member_cookie).send().await?;
        assert_eq!(error(by_member).await?, (403, "forbidden".into()));
        let own = session(f, Method::POST, &reset_path(admin.id), &cookie).send().await?;
        assert_eq!(error(own).await?, (409, "own_account".into()));
        let disabled = session(f, Method::POST, &reset_path(off.id), &cookie).send().await?;
        assert_eq!(error(disabled).await?.0, 409);
        let unknown = session(f, Method::POST, &reset_path(uuid::Uuid::now_v7()), &cookie).send().await?;
        assert_eq!(unknown.status(), 404);
        assert_eq!(live_links(f, off.id).await? + live_links(f, admin.id).await?, 0);

        // The link once, lasting 24 hours; the list shows only until when.
        let before = time::OffsetDateTime::now_utc();
        let (made, first) = make_link(f, &cookie, ana.id).await?;
        assert_eq!(first.len(), 43, "32 random bytes, URL-safe");
        let expires = time::OffsetDateTime::parse(made["expires_at"].as_str().ok_or("expiry")?, &time::format_description::well_known::Rfc3339)?;
        let lasts = expires - before;
        assert!(lasts > time::Duration::hours(24) - time::Duration::minutes(1) && lasts <= time::Duration::hours(24) + time::Duration::minutes(1), "{lasts}");
        let (row, text) = listed(f, &cookie, ana.id).await?;
        assert_eq!(row["reset_pending_until"], made["expires_at"]);
        assert!(!text.contains(&first), "the list never holds the token");
        let (others, _) = listed(f, &cookie, off.id).await?;
        assert_eq!(others["reset_pending_until"], Value::Null);

        // A second link revokes the first.
        let (_, second) = make_link(f, &cookie, ana.id).await?;
        assert_ne!(first, second);
        assert_eq!(live_links(f, ana.id).await?, 1);
        let first_revoked: bool = sqlx::query_scalar("SELECT revoked_at IS NOT NULL FROM password_resets WHERE token_hash = sha256(convert_to($1, 'UTF8'))")
            .bind(&first)
            .fetch_one(&f.pool)
            .await?;
        assert!(first_revoked, "the first link is revoked");

        // DELETE revokes the live one; a member can't, and with none live it's 404.
        let by_member = session(f, Method::DELETE, &reset_path(ana.id), &member_cookie).send().await?;
        assert_eq!(by_member.status(), 403);
        let revoked = session(f, Method::DELETE, &reset_path(ana.id), &cookie).send().await?;
        assert_eq!(revoked.status(), 204);
        assert_eq!(live_links(f, ana.id).await?, 0);
        assert_eq!(listed(f, &cookie, ana.id).await?.0["reset_pending_until"], Value::Null);
        let again = session(f, Method::DELETE, &reset_path(ana.id), &cookie).send().await?;
        assert_eq!(again.status(), 404);

        // Audited with the administrator as the actor, by the person's id; the token in no audit row, no stored row
        // and no log line.
        let made_by_admin = |action: &str| ("admin".to_owned(), Some(admin.id), ana.id.to_string(), action.to_owned());
        assert_eq!(account_audit(f, ana.id).await?, [made_by_admin("create"), made_by_admin("create"), made_by_admin("delete")]);
        for token in [&first, &second] {
            assert!(!token_stored(f, token).await?, "the token is stored or audited");
            assert!(!logs.text()?.contains(token.as_str()), "the token reached a log line");
        }
        Ok(())
    })
    .await
}

async fn set_disabled(
    f: &Fixture,
    cookie: &str,
    id: uuid::Uuid,
    disabled: bool,
) -> Result<Response> {
    Ok(
        session(f, Method::PATCH, &format!("/api/v1/users/{id}"), cookie)
            .json(&json!({"disabled": disabled}))
            .send()
            .await?,
    )
}

async fn lookup(f: &Fixture, token: &str) -> Result<Response> {
    Ok(
        f.post("/api/v1/password-resets/lookup", &json!({"token": token}))
            .await?,
    )
}

async fn accept(f: &Fixture, token: &str, password: &str) -> Result<Response> {
    Ok(f.post(
        "/api/v1/password-resets/accept",
        &json!({"token": token, "new_password": password}),
    )
    .await?)
}

/// A refusal's status and whole body, to compare refusals with each other.
async fn refusal(response: Response) -> Result<(u16, Value)> {
    Ok((response.status().as_u16(), response.json().await?))
}

/// A long password nobody else uses.
fn fresh_password() -> String {
    format!("a new long passphrase {}", uuid::Uuid::now_v7().simple())
}

// TEST: GW-I-432
/// The link sets the password once. The login limiter counts every lookup, accept and sign-in from one address (10 a
/// minute), so the refusals are their own test, with a gateway of their own.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_432_a_reset_link_sets_the_password_once(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (admin, cookie) = f.admin().await?;
        let (ana, ana_cookie) = f.member("ana@example.invalid").await?;
        let made = session(f, Method::POST, "/api/v1/tokens", &ana_cookie)
            .json(&json!({"name": "laptop", "expires_in_days": 30}))
            .send()
            .await?;
        assert_eq!(made.status(), 201);
        let api_token = made.json::<Value>().await?["token"].as_str().ok_or("no API token")?.to_owned();
        let (link, token) = make_link(f, &cookie, ana.id).await?;

        // Lookup names the account; a weak password is refused naming new_password, and leaves the link working.
        let found: Value = lookup(f, &token).await?.json().await?;
        assert_eq!(found["email"], "ana@example.invalid");
        assert_eq!(found["expires_at"], link["expires_at"]);
        let weak = accept(f, &token, "short").await?;
        assert_eq!(weak.status(), 400);
        let weak: Value = weak.json().await?;
        assert_eq!(weak["error"]["details"][0]["field"], "new_password", "{weak}");
        assert_eq!(live_links(f, ana.id).await?, 1, "the weak password left the link working");

        // A good one: the password changes, every session ends, nobody is signed in, API tokens keep working.
        let old_hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1").bind(ana.id).fetch_one(&f.pool).await?;
        let password = fresh_password();
        let accepted = accept(f, &token, &password).await?;
        assert_eq!(accepted.status(), 204);
        assert!(accepted.headers().get("set-cookie").is_none(), "nobody is signed in");
        let new_hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1").bind(ana.id).fetch_one(&f.pool).await?;
        assert_ne!(old_hash, new_hash);
        assert_eq!(f.get("/api/v1/auth/me", &ana_cookie).await?.status(), 401);
        let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions WHERE user_id = $1").bind(ana.id).fetch_one(&f.pool).await?;
        assert_eq!(sessions, 0, "every session of the person ended");
        let by_token = f.client.get(f.url("/api/v1/auth/me")).bearer_auth(&api_token).send().await?;
        assert_eq!(by_token.status(), 200, "the person's API tokens keep working");
        let new = f.post("/api/v1/auth/login", &json!({"email": "ana@example.invalid", "password": password})).await?;
        assert_eq!(new.status(), 200);

        // One account replace by the person, naming the link's maker by id.
        let rows: Vec<(String, Option<uuid::Uuid>, String, String)> = sqlx::query_as(
            "SELECT actor_kind, actor_user_id, item, action FROM admin_audit WHERE area = 'account' AND action = 'replace'",
        )
        .fetch_all(&f.pool)
        .await?;
        assert_eq!(rows, [("user".to_owned(), Some(ana.id), format!("password_reset:{}", admin.id), "replace".to_owned())]);
        Ok(())
    })
    .await
}

// TEST: GW-I-432
/// The same link again, an expired one, a revoked one and an unknown one are refused alike, and change nothing.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_432_used_expired_revoked_and_unknown_links_are_refused_alike(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (ana, _) = f.member("ana@example.invalid").await?;
        let (_, used) = make_link(f, &cookie, ana.id).await?;
        assert_eq!(accept(f, &used, &fresh_password()).await?.status(), 204);
        let (_, expired) = make_link(f, &cookie, ana.id).await?;
        sqlx::query("UPDATE password_resets SET created_at = CURRENT_TIMESTAMP - INTERVAL '2 hours', expires_at = CURRENT_TIMESTAMP - INTERVAL '1 second' WHERE token_hash = sha256(convert_to($1, 'UTF8'))")
            .bind(&expired)
            .execute(&f.pool)
            .await?;
        let (_, revoked) = make_link(f, &cookie, ana.id).await?;
        assert_eq!(session(f, Method::DELETE, &reset_path(ana.id), &cookie).send().await?.status(), 204);
        let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1").bind(ana.id).fetch_one(&f.pool).await?;
        let first = refusal(accept(f, &used, &fresh_password()).await?).await?;
        assert_eq!(first.0, 400);
        assert_eq!(first.1["error"]["code"], "reset_invalid");
        for unusable in [expired.as_str(), revoked.as_str(), "not-a-real-reset-link"] {
            assert_eq!(refusal(accept(f, unusable, &fresh_password()).await?).await?, first, "{unusable}");
        }
        assert_eq!(refusal(lookup(f, &used).await?).await?, first);
        assert_eq!(refusal(lookup(f, &expired).await?).await?, first);
        let after: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1").bind(ana.id).fetch_one(&f.pool).await?;
        assert_eq!(hash, after, "no refused link changed the password");
        Ok(())
    })
    .await
}

// TEST: GW-I-433
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_433_reset_links_under_contention_and_limits(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (ana, _) = f.member("ana@example.invalid").await?;
        let (ben, _) = f.member("ben@example.invalid").await?;

        // Two accepts of one link at once: exactly one wins.
        let (_, token) = make_link(f, &cookie, ana.id).await?;
        let (first, second) = (fresh_password(), fresh_password());
        let (one, two) = tokio::join!(accept(f, &token, &first), accept(f, &token, &second));
        let mut statuses = [one?.status().as_u16(), two?.status().as_u16()];
        statuses.sort_unstable();
        assert_eq!(statuses, [204, 400], "exactly one accept wins");
        let used: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM password_resets WHERE user_id = $1 AND used_at IS NOT NULL",
        )
        .bind(ana.id)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(used, 1);

        // An account disabled after its link was made can't use it.
        let (_, held) = make_link(f, &cookie, ben.id).await?;
        let disabled = session(
            f,
            Method::PATCH,
            &format!("/api/v1/users/{}", ben.id),
            &cookie,
        )
        .json(&json!({"disabled": true}))
        .send()
        .await?;
        assert_eq!(disabled.status(), 200);
        assert_eq!(
            error(lookup(f, &held).await?).await?,
            (400, "reset_invalid".into())
        );
        assert_eq!(
            error(accept(f, &held, &fresh_password()).await?).await?,
            (400, "reset_invalid".into())
        );

        // Lookups and accepts count against the login limiter (10 a minute per address), both of them.
        let mut refused = None;
        for attempt in 0..12 {
            let response = if attempt % 2 == 0 {
                lookup(f, "not-a-real-reset-link").await?
            } else {
                accept(f, "not-a-real-reset-link", &fresh_password()).await?
            };
            if response.status() == 429 {
                refused = Some(attempt);
                break;
            }
            assert_eq!(error(response).await?, (400, "reset_invalid".into()));
        }
        assert!(
            refused.is_some_and(|attempt| attempt <= 10),
            "the limiter never answered: {refused:?}"
        );
        assert_eq!(lookup(f, "not-a-real-reset-link").await?.status(), 429);
        assert_eq!(
            accept(f, "not-a-real-reset-link", &fresh_password())
                .await?
                .status(),
            429
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-433
// The person's accept and a new link for the same account take the account's row first, then the link's: one waits
// for the other, and neither is ended as a deadlock.
#[sqlx::test]
#[ignore = "requires PostgreSQL"]
async fn gw_i_433_an_accept_and_a_new_link_wait_for_each_other(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (ana, _) = f.member("ana@example.invalid").await?;
        let (_, token) = make_link(f, &cookie, ana.id).await?;
        // Hold the account's row as making a link does, then let the accept run into it.
        let mut maker = f.pool.begin().await?;
        sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
            .bind(ana.id)
            .execute(&mut *maker)
            .await?;
        let accepting = {
            let (client, url, origin) = (
                f.client.clone(),
                f.url("/api/v1/password-resets/accept"),
                f.origin().to_owned(),
            );
            let body = json!({"token": token, "new_password": fresh_password()});
            tokio::spawn(async move {
                client
                    .post(url)
                    .header("origin", origin)
                    .json(&body)
                    .send()
                    .await
            })
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_mins(1);
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
                 AND wait_event_type = 'Lock' AND pid <> pg_backend_pid()",
            )
            .fetch_one(&f.pool)
            .await?;
            if waiting > 0 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the accept never reached the account's row"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // The new link revokes the live one, as making a link does, and commits.
        let revoked = sqlx::query(
            "UPDATE password_resets SET revoked_at = CURRENT_TIMESTAMP \
             WHERE user_id = $1 AND used_at IS NULL AND revoked_at IS NULL",
        )
        .bind(ana.id)
        .execute(&mut *maker)
        .await;
        assert_eq!(
            revoked.map_err(|error| error.to_string())?.rows_affected(),
            1,
            "making the new link revokes the held one without a deadlock"
        );
        maker.commit().await?;
        let answer = accepting.await??;
        assert_eq!(
            error(answer).await?,
            (400, "reset_invalid".into()),
            "the accept then finds its link revoked"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-433
// Disabling an account, and any other change of its password, revokes its live link: enabling it again doesn't bring
// the link back.
#[sqlx::test]
#[ignore = "requires PostgreSQL"]
async fn gw_i_433_a_disable_or_another_password_change_revokes_the_link(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (ana, _) = f.member("ana@example.invalid").await?;
        let (ben, ben_cookie) = f.member("ben@example.invalid").await?;
        let (cy, _) = f.member("cy@example.invalid").await?;

        let (_, held) = make_link(f, &cookie, ana.id).await?;
        let disabled = set_disabled(f, &cookie, ana.id, true).await?;
        assert_eq!(disabled.status(), 200);
        let answer: Value = disabled.json().await?;
        assert_eq!(
            answer["reset_pending_until"],
            Value::Null,
            "the disable's answer"
        );
        assert_eq!(
            live_links(f, ana.id).await?,
            0,
            "a disable revokes the link"
        );
        assert_eq!(set_disabled(f, &cookie, ana.id, false).await?.status(), 200);
        assert_eq!(
            error(lookup(f, &held).await?).await?,
            (400, "reset_invalid".into()),
            "enabling the account again doesn't bring the link back"
        );

        // The person's own change on the account page.
        let (_, held) = make_link(f, &cookie, ben.id).await?;
        let changed = session(f, Method::POST, "/api/v1/auth/password", &ben_cookie)
            .json(&json!({"current_password": f.password(), "new_password": fresh_password()}))
            .send()
            .await?;
        assert_eq!(changed.status(), 204);
        assert_eq!(
            live_links(f, ben.id).await?,
            0,
            "the person's own change revokes the link"
        );
        assert_eq!(
            error(lookup(f, &held).await?).await?,
            (400, "reset_invalid".into())
        );

        // The host's reset-password.
        let (_, held) = make_link(f, &cookie, cy.id).await?;
        let cancel = tokio_util::sync::CancellationToken::new();
        tqa_gateway::reset_password_in(
            &f.pool,
            f.config(),
            "cy@example.invalid",
            secrecy::SecretString::from(fresh_password()),
            &cancel,
        )
        .await?;
        assert_eq!(
            live_links(f, cy.id).await?,
            0,
            "the host's reset revokes the link"
        );
        assert_eq!(
            error(lookup(f, &held).await?).await?,
            (400, "reset_invalid".into())
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-434
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_434_the_host_makes_a_reset_link(pool: PgPool) -> TestResult {
    let logs = capture_logs()?;
    support::run(pool, async |f| {
        let (admin, _) = f.admin().await?;
        let (off, _) = f.member("off@example.invalid").await?;
        sqlx::query("UPDATE users SET disabled_at = CURRENT_TIMESTAMP WHERE id = $1")
            .bind(off.id)
            .execute(&f.pool)
            .await?;
        let cancel = tokio_util::sync::CancellationToken::new();
        // An unknown or disabled email is refused, naming why, and makes no row.
        let unknown = tqa_gateway::reset_link_in(&f.pool, f.config(), "nobody@example.invalid", &cancel).await;
        assert!(matches!(unknown, Err(tqa_gateway::GatewayError::UserNotFound)), "{unknown:?}");
        let disabled = tqa_gateway::reset_link_in(&f.pool, f.config(), "off@example.invalid", &cancel).await;
        assert!(matches!(disabled, Err(tqa_gateway::GatewayError::Conflict("account_disabled"))), "{disabled:?}");
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM password_resets").fetch_one(&f.pool).await?;
        assert_eq!(rows, 0);

        // TEST: GW-I-626. For such an address the command names the administrators who can sign in, and nobody else.
        let (second, _) = f.member("a-second@example.invalid").await?;
        let (gone, _) = f.member("gone@example.invalid").await?;
        f.member("member@example.invalid").await?;
        sqlx::query("UPDATE users SET role = 'admin' WHERE id = ANY($1)")
            .bind(vec![second.id, gone.id])
            .execute(&f.pool)
            .await?;
        sqlx::query("UPDATE users SET disabled_at = CURRENT_TIMESTAMP WHERE id = $1")
            .bind(gone.id)
            .execute(&f.pool)
            .await?;
        assert_eq!(
            tqa_gateway::active_admins_in(&f.pool, f.config(), &cancel).await?,
            ["a-second@example.invalid", "admin@example.invalid"]
        );

        // An administrator who forgot their password gets a link on the public origin with no maker.
        let made = tqa_gateway::reset_link_in(&f.pool, f.config(), "ADMIN@example.invalid", &cancel).await?;
        assert_eq!(made.email, "admin@example.invalid");
        let link = secrecy::ExposeSecret::expose_secret(&made.link).to_owned();
        let origin = f.config().public_origin().as_str().trim_end_matches('/');
        let token = link.strip_prefix(&format!("{origin}/reset/")).ok_or_else(|| format!("not a reset link: {link}"))?;
        assert_eq!(token.len(), 43);
        let maker: Option<uuid::Uuid> = sqlx::query_scalar("SELECT created_by FROM password_resets WHERE user_id = $1 AND used_at IS NULL AND revoked_at IS NULL")
            .bind(admin.id)
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(maker, None, "a host link has no maker");
        assert_eq!(account_audit(f, admin.id).await?, [("system".to_owned(), None, admin.id.to_string(), "create".to_owned())]);

        // Used, it is audited as the person's, naming the host.
        assert_eq!(accept(f, token, &fresh_password()).await?.status(), 204);
        let replaced: Vec<(String, Option<uuid::Uuid>, String)> = sqlx::query_as(
            "SELECT actor_kind, actor_user_id, item FROM admin_audit WHERE area = 'account' AND action = 'replace'",
        )
        .fetch_all(&f.pool)
        .await?;
        assert_eq!(replaced, [("user".to_owned(), Some(admin.id), "password_reset:host".to_owned())]);
        assert!(!token_stored(f, token).await?);
        assert!(!logs.text()?.contains(token), "the token reached a log line");
        Ok(())
    })
    .await
}

// TEST: GW-I-434
/// The binary's arguments: `reset-link <email> [gateway.toml]`, refused without an email or with one more.
#[test]
fn gw_i_434_reset_link_takes_an_email_and_a_configuration_path() -> TestResult {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_tqa-gateway"))
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .output()
    };
    for (args, line) in [
        (
            vec!["reset-link"],
            "reset-link requires the account's email",
        ),
        (
            vec!["reset-link", "ana@example.invalid", "gateway.toml", "more"],
            "unexpected reset-link argument",
        ),
    ] {
        let output = run(&args)?;
        let stderr = String::from_utf8(output.stderr)?;
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert_eq!(
            stderr,
            format!("tqa-gateway: invalid gateway configuration: {line}\n")
        );
        assert!(output.stdout.is_empty());
    }
    Ok(())
}

// TEST: GW-I-434
/// The binary itself, on the test's own database and at the default log level: its standard output is exactly the
/// link, one line, which a script (the installer's `--reset-password`) prints as it is; the gateway's own log line goes
/// to standard error, without the token. The server keeps its logs on standard output; only the commands move them.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_434_the_binary_prints_only_the_link_and_logs_to_stderr(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (admin, _) = f.admin().await?;
        let dir = tempfile::tempdir()?;
        let origin = f.config().public_origin().as_str().trim_end_matches('/').to_owned();
        let config = dir.path().join("gateway.toml");
        std::fs::write(
            &config,
            format!(
                "listen='127.0.0.1:0'\npublic_origin='{origin}'\nmodels_path='models.toml'\n[storage]\nroot='{}'\n",
                dir.path().join("storage").display()
            ),
        )?;
        // The test's own database: the server's address with this test's database name.
        let mut database = url::Url::parse(&std::env::var("TQA_DATABASE_URL")?)?;
        let name = f.pool.connect_options().get_database().ok_or("no database name")?.to_owned();
        database.set_path(&format!("/{name}"));
        let reset_link = async |email: &str| {
            tokio::process::Command::new(env!("CARGO_BIN_EXE_tqa-gateway"))
                .arg("reset-link")
                .arg(email)
                .arg(&config)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("TQA_DATABASE_URL", database.as_str())
                .env("TQA_INSTALL_KEY_FILE", dir.path().join("install.key"))
                .output()
                .await
        };
        let output = reset_link("ADMIN@example.invalid").await?;
        let stdout = String::from_utf8(output.stdout)?;
        let stderr = String::from_utf8(output.stderr)?;
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let token = stdout
            .strip_prefix(&format!("{origin}/reset/"))
            .and_then(|rest| rest.strip_suffix('\n'))
            .ok_or("standard output isn't exactly the link")?;
        assert!(
            !token.is_empty() && !token.contains(char::is_whitespace),
            "standard output is one line, the link"
        );
        assert!(stderr.contains("password reset link made from the host"), "the log line goes to standard error: {stderr}");
        assert!(!stderr.contains(token), "no log line holds the token");
        assert_eq!(live_links(f, admin.id).await?, 1);

        // TEST: GW-I-626. An address it can't make a link for: it fails, names who can sign in as an administrator on
        // standard error, where the installer reads it, and leaves standard output empty.
        let output = reset_link("nobody@example.invalid").await?;
        let stderr = String::from_utf8(output.stderr)?;
        assert!(!output.status.success(), "{stderr}");
        assert_eq!(String::from_utf8(output.stdout)?, "");
        let named: Vec<&str> = stderr
            .lines()
            .filter_map(|line| line.strip_prefix("administrator: "))
            .collect();
        assert_eq!(named, ["admin@example.invalid"], "{stderr}");
        Ok(())
    })
    .await
}

/// A password sign-in: its answer and the session cookie it set.
async fn sign_in(f: &Fixture, email: &str, password: &str) -> Result<(Value, String)> {
    let response = f
        .post(
            "/api/v1/auth/login",
            &json!({"email": email, "password": password}),
        )
        .await?;
    assert_eq!(response.status(), 200);
    let cookie = response
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .ok_or("no session cookie")?
        .to_owned();
    Ok((response.json().await?, cookie))
}

async fn me(f: &Fixture, cookie: &str) -> Result<Value> {
    let response = f.get("/api/v1/auth/me", cookie).await?;
    assert_eq!(response.status(), 200);
    Ok(response.json().await?)
}

const NOTICE: &str = "/api/v1/auth/me/reset-notice";

// TEST: GW-I-440
/// After a reset, the person's sign-in and account answers say who made the link and when (ADR-0043, Web), until they
/// dismiss it: the maker's email as it was at the reset, none for the host; a newer reset replaces it; dismissing is
/// the person's own, by session, and is idempotent; nothing of it reaches a log line.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_440_the_person_is_told_who_reset_their_password_until_they_dismiss_it(
    pool: PgPool,
) -> TestResult {
    let logs = capture_logs()?;
    support::run(pool, async |f| {
        let (admin, cookie) = f.admin().await?;
        let (ana, ana_cookie) = f.member("ana@example.invalid").await?;
        let made = session(f, Method::POST, "/api/v1/tokens", &ana_cookie)
            .json(&json!({"name": "laptop", "expires_in_days": 30}))
            .send()
            .await?;
        assert_eq!(made.status(), 201);
        let api_token = made.json::<Value>().await?["token"].as_str().ok_or("no API token")?.to_owned();
        let quiet = me(f, &ana_cookie).await?;
        assert!(quiet.get("reset_notice").is_none(), "no reset, no notice: {quiet}");

        // An administrator's link, used: sign-in and the account answer name the maker and when it was used.
        let (_, token) = make_link(f, &cookie, ana.id).await?;
        let password = fresh_password();
        assert_eq!(accept(f, &token, &password).await?.status(), 204);
        let (signed, ana_cookie) = sign_in(f, "ana@example.invalid", &password).await?;
        let notice = &signed["reset_notice"];
        assert_eq!(notice["maker_email"], "admin@example.invalid", "{signed}");
        let used_at = notice["used_at"].as_str().ok_or("no used_at")?.to_owned();
        let same: bool = sqlx::query_scalar(
            "SELECT u.reset_notice_used_at = r.used_at FROM users u JOIN password_resets r ON r.user_id = u.id WHERE u.id = $1",
        )
        .bind(ana.id)
        .fetch_one(&f.pool)
        .await?;
        assert!(same, "the notice's time is the link's use");
        // The maker's email as it was: a later change of the administrator's address doesn't rewrite it.
        sqlx::query("UPDATE users SET email = 'renamed@example.invalid' WHERE id = $1")
            .bind(admin.id)
            .execute(&f.pool)
            .await?;
        assert_eq!(me(f, &ana_cookie).await?["reset_notice"], json!({"maker_email": "admin@example.invalid", "used_at": used_at}));

        // A newer reset, from the host, replaces it: no maker.
        let cancel = tokio_util::sync::CancellationToken::new();
        let host = tqa_gateway::reset_link_in(&f.pool, f.config(), "ana@example.invalid", &cancel).await?;
        let link = secrecy::ExposeSecret::expose_secret(&host.link).to_owned();
        let host_token = link.rsplit('/').next().ok_or("no token")?.to_owned();
        let password = fresh_password();
        assert_eq!(accept(f, &host_token, &password).await?.status(), 204);
        let (signed, ana_cookie) = sign_in(f, "ana@example.invalid", &password).await?;
        assert_eq!(signed["reset_notice"]["maker_email"], Value::Null, "{signed}");
        assert_ne!(signed["reset_notice"]["used_at"], json!(used_at), "the newer reset's time");

        // Dismissing is the person's own, by session with the exact Origin: not by API token, not cross-site.
        let by_token = f.client.delete(f.url(NOTICE)).bearer_auth(&api_token).send().await?;
        assert_eq!(error(by_token).await?, (403, "session_required".to_owned()));
        let no_origin = f.client.delete(f.url(NOTICE)).header("cookie", &ana_cookie).send().await?;
        assert_eq!(error(no_origin).await?.0, 403);
        assert!(me(f, &ana_cookie).await?.get("reset_notice").is_some(), "the refusals kept the notice");
        for _ in 0..2 {
            let dismissed = session(f, Method::DELETE, NOTICE, &ana_cookie).send().await?;
            assert_eq!(dismissed.status(), 204, "dismissing again is no error");
        }
        let after = me(f, &ana_cookie).await?;
        assert!(after.get("reset_notice").is_none(), "dismissed: {after}");
        let (signed, _) = sign_in(f, "ana@example.invalid", &password).await?;
        assert!(signed.get("reset_notice").is_none(), "nor at the next sign-in: {signed}");

        // Read before the store check below, whose own statement the store's debug log quotes with its literal email.
        let text = logs.text()?;
        for secret in [token.as_str(), host_token.as_str(), "admin@example.invalid"] {
            assert!(!text.contains(secret), "a log line holds {secret}");
        }

        // The store keeps a notice whole: a maker without a time is refused (users_reset_notice_whole).
        let half = sqlx::query(
            "UPDATE users SET reset_notice_maker_email = 'admin@example.invalid', reset_notice_used_at = NULL \
             WHERE id = $1",
        )
        .bind(ana.id)
        .execute(&f.pool)
        .await;
        let refused = half.err().and_then(|error| error.into_database_error().and_then(|db| db.constraint().map(str::to_owned)));
        assert_eq!(refused.as_deref(), Some("users_reset_notice_whole"));

        Ok(())
    })
    .await
}

// TEST: GW-I-441
/// Dismissing the notice can't hide who reset the password (ADR-0043, Consequences): whoever used the link may dismiss
/// the notice from their own session, but the account's answers keep `last_reset`, the latest reset's maker and time,
/// with no dismiss and no expiry, until a newer reset replaces it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_441_a_dismissed_notice_still_shows_who_last_reset_the_password(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (ana, _) = f.member("ana@example.invalid").await?;
        // The administrator uses the link themselves, signs in as the member and dismisses the notice.
        let (_, token) = make_link(f, &cookie, ana.id).await?;
        let password = fresh_password();
        assert_eq!(accept(f, &token, &password).await?.status(), 204);
        let (signed, taken) = sign_in(f, "ana@example.invalid", &password).await?;
        let used_at = signed["reset_notice"]["used_at"].clone();
        let dismissed = session(f, Method::DELETE, NOTICE, &taken).send().await?;
        assert_eq!(dismissed.status(), 204);
        let expected = json!({"maker_email": "admin@example.invalid", "used_at": used_at});
        // The account still says who last reset it, in the account answer and at the next sign-in.
        let after = me(f, &taken).await?;
        assert!(
            after.get("reset_notice").is_none(),
            "the notice itself is dismissed: {after}"
        );
        assert_eq!(after["last_reset"], expected, "{after}");
        let (signed, _) = sign_in(f, "ana@example.invalid", &password).await?;
        assert_eq!(signed["last_reset"], expected, "{signed}");

        // Only a newer reset replaces it, here from the host: no maker, a later time, and the notice is unread again.
        let cancel = tokio_util::sync::CancellationToken::new();
        let host =
            tqa_gateway::reset_link_in(&f.pool, f.config(), "ana@example.invalid", &cancel).await?;
        let link = secrecy::ExposeSecret::expose_secret(&host.link).to_owned();
        let host_token = link.rsplit('/').next().ok_or("no token")?.to_owned();
        let password = fresh_password();
        assert_eq!(accept(f, &host_token, &password).await?.status(), 204);
        let (signed, _) = sign_in(f, "ana@example.invalid", &password).await?;
        assert_eq!(signed["last_reset"]["maker_email"], Value::Null, "{signed}");
        assert_ne!(
            signed["last_reset"]["used_at"], used_at,
            "the newer reset's time"
        );
        assert_eq!(
            signed["reset_notice"], signed["last_reset"],
            "the notice is back: {signed}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-443
/// The host's `reset-password` is a reset too (decided on 15 Dec 2026): it sets `last_reset` with no maker and the time,
/// and the notice is unread again, so the account page says the password was last reset on the server.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_443_the_hosts_reset_password_is_the_last_reset(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        let (ana, _) = f.member("ana@example.invalid").await?;
        // An administrator's link first, its notice read.
        let (_, token) = make_link(f, &cookie, ana.id).await?;
        let password = fresh_password();
        assert_eq!(accept(f, &token, &password).await?.status(), 204);
        let (signed, taken) = sign_in(f, "ana@example.invalid", &password).await?;
        let linked_at = signed["last_reset"]["used_at"].clone();
        assert_eq!(
            session(f, Method::DELETE, NOTICE, &taken)
                .send()
                .await?
                .status(),
            204
        );
        // Then the host sets a password.
        let password = fresh_password();
        let cancel = tokio_util::sync::CancellationToken::new();
        tqa_gateway::reset_password_in(
            &f.pool,
            f.config(),
            "ana@example.invalid",
            secrecy::SecretString::from(password.clone()),
            &cancel,
        )
        .await?;
        let (signed, _) = sign_in(f, "ana@example.invalid", &password).await?;
        assert_eq!(signed["last_reset"]["maker_email"], Value::Null, "{signed}");
        assert_ne!(
            signed["last_reset"]["used_at"], linked_at,
            "the host's reset's time: {signed}"
        );
        assert_eq!(
            signed["reset_notice"], signed["last_reset"],
            "the notice is unread again: {signed}"
        );
        Ok(())
    })
    .await
}
