//! GW-I-472: behind an HTTPS proxy each person has their own limit for sign-ins and for failed API tokens. The proxy's
//! `X-Forwarded-For` counts only when the connection comes from an address the administrator named in `[server]
//! trusted_proxies`, and then its rightmost address that isn't such a proxy: anything else in it, anyone can write.
//! Without the setting everything is as before: the connection's address counts, whatever a header says. Here the
//! connection always comes from 127.0.0.1.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The proxy is where the test connects from.
const NAMED: &str = "[server]\ntrusted_proxies=['127.0.0.1']";
/// The proxy is somewhere else.
const ANOTHER: &str = "[server]\ntrusted_proxies=['192.0.2.1', '198.18.0.0/24']";
const KIM: &str = "203.0.113.7";
const LEE: &str = "203.0.113.8";
/// Sign-ins an address has a minute, right or wrong.
const SIGN_INS: usize = 10;
/// Failed API tokens an address has a minute.
const TOKENS: usize = 30;

/// A sign-in as the administrator, `from` in the header if at all: its status.
async fn signs_in(f: &Fixture, from: Option<&str>, right: bool) -> Result<u16> {
    let password = if right {
        f.password()
    } else {
        "not the password"
    };
    let mut request = f
        .client
        .post(f.url("/api/v1/auth/login"))
        .header("origin", f.origin())
        .json(&json!({"email": "admin@example.invalid", "password": password}));
    if let Some(from) = from {
        request = request.header("x-forwarded-for", from);
    }
    Ok(request.send().await?.status().as_u16())
}

/// Wrong passwords until the limit answers, the header given by the try's number: how many were let through.
async fn let_through(f: &Fixture, header: impl Fn(usize) -> Option<String>) -> Result<usize> {
    for attempt in 0..=SIGN_INS {
        match signs_in(f, header(attempt).as_deref(), false).await? {
            401 => {}
            429 => return Ok(attempt),
            other => return Err(format!("a wrong password answered {other}").into()),
        }
    }
    Ok(SIGN_INS + 1)
}

// TEST: GW-I-472
/// As before, without the setting and with one that names another proxy: a header that says someone else each time buys
/// nobody a single try. The connection's address counts, and setting up the administrator has used some of its tries.
async fn a_header_from_anyone_counts_for_nothing(pool: PgPool, config: &str) -> TestResult {
    support::run_configured(pool, None, config, async |f| {
        f.admin().await?;
        let tries = let_through(f, |attempt| Some(format!("203.0.113.{attempt}"))).await?;
        assert!(
            tries < SIGN_INS + 1,
            "{tries} tries by writing another address each time"
        );
        assert_eq!(
            signs_in(f, None, true).await?,
            429,
            "the same address, with no header"
        );
        Ok(())
    })
    .await
}

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_472_without_the_setting_a_header_counts_for_nothing(pool: PgPool) -> TestResult {
    a_header_from_anyone_counts_for_nothing(pool, "").await
}

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_472_a_header_from_who_isnt_the_proxy_counts_for_nothing(pool: PgPool) -> TestResult {
    a_header_from_anyone_counts_for_nothing(pool, ANOTHER).await
}

// TEST: GW-I-472
/// Two people behind the proxy: one uses up their tries, the other signs in, and so does the first one's link of an
/// invitation, which counts with the sign-ins.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_472_one_persons_tries_are_not_anothers(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, NAMED, async |f| {
        f.admin().await?;
        assert_eq!(let_through(f, |_| Some(KIM.into())).await?, SIGN_INS);
        assert_eq!(signs_in(f, Some(KIM), true).await?, 429, "Kim");
        assert_eq!(signs_in(f, Some(LEE), true).await?, 200, "Lee");
        let invited = async |from: &str| -> Result<u16> {
            let token = "A".repeat(43);
            Ok(f.client
                .post(f.url("/api/v1/invitations/lookup"))
                .header("origin", f.origin())
                .json(&json!({"token": token}))
                .header("x-forwarded-for", from)
                .send()
                .await?
                .status()
                .as_u16())
        };
        assert_eq!(invited(KIM).await?, 429, "Kim opens an invitation");
        assert_ne!(invited(LEE).await?, 429, "Lee opens one");
        Ok(())
    })
    .await
}

// TEST: GW-I-472
/// Every way in that shares the sign-ins' limit counts by the person: once Kim's tries are used up, each refuses Kim, and
/// none refuses Lee.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_472_every_way_in_counts_by_the_person(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, NAMED, async |f| {
        let (_, cookie) = f.admin().await?;
        assert_eq!(let_through(f, |_| Some(KIM.into())).await?, SIGN_INS);
        let token = "A".repeat(43);
        let password = "a new long passphrase";
        let ways = [
            ("invitations/lookup", json!({"token": token})),
            (
                "invitations/accept",
                json!({"token": token, "password": password}),
            ),
            ("password-resets/lookup", json!({"token": token})),
            (
                "password-resets/accept",
                json!({"token": token, "new_password": password}),
            ),
            (
                "auth/password",
                json!({"current_password": "not the password", "new_password": password}),
            ),
        ];
        for (path, body) in &ways {
            let asks = async |from: &str| -> Result<u16> {
                Ok(f.client
                    .post(f.url(&format!("/api/v1/{path}")))
                    .header("origin", f.origin())
                    .header("cookie", &cookie)
                    .header(
                        "idempotency-key",
                        format!("{from}-{}", path.replace('/', "-")),
                    )
                    .header("x-forwarded-for", from)
                    .json(body)
                    .send()
                    .await?
                    .status()
                    .as_u16())
            };
            assert_eq!(asks(KIM).await?, 429, "Kim, {path}");
            let lee = asks(LEE).await?;
            assert!(
                (400..404).contains(&lee),
                "Lee is heard and refused for the words alone, {path}: {lee}"
            );
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-472
/// What a person writes into the header themselves stands to the left of what the proxy adds, and buys nothing.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_472_a_header_of_ones_own_through_the_proxy_buys_nothing(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, NAMED, async |f| {
        f.admin().await?;
        let tries = let_through(f, |attempt| Some(format!("198.51.100.{attempt}, {KIM}"))).await?;
        assert_eq!(tries, SIGN_INS);
        // Nor does it cost the one whose address was written there.
        assert_eq!(signs_in(f, Some("198.51.100.1"), true).await?, 200);
        Ok(())
    })
    .await
}

// TEST: GW-I-472
/// The same for API tokens: one computer with an old token shuts out nobody else's valid one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_472_one_computers_old_token_shuts_out_nobody_else(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, NAMED, async |f| {
        let (_, cookie) = f.admin().await?;
        let (status, made) = support::call(
            f,
            Method::POST,
            "/api/v1/tokens",
            &cookie,
            (
                Some(json!({"name": "program", "expires_in_days": 30})),
                None,
            ),
        )
        .await?;
        assert_eq!(status, 201, "{made}");
        let valid = made["token"].as_str().ok_or("token")?.to_owned();
        let me = async |token: &str, from: &str| -> Result<u16> {
            Ok(f.client
                .get(f.url("/api/v1/auth/me"))
                .bearer_auth(token)
                .header("x-forwarded-for", from)
                .send()
                .await?
                .status()
                .as_u16())
        };
        for _ in 0..TOKENS {
            assert_eq!(me("tqa_pat_wrong", KIM).await?, 401);
        }
        assert_ne!(me(&valid, KIM).await?, 200, "Kim's computer is shut out");
        assert_eq!(me(&valid, LEE).await?, 200, "Lee's isn't");
        Ok(())
    })
    .await
}

// TEST: GW-I-472
/// A sandbox is known by its connection alone, whatever the setting says: its runtime's token works from its own address,
/// and a header names no other one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_472_a_sandbox_is_known_by_its_connection_alone(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, NAMED, async |f| {
        let (user, _) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let _runtime = f.runtime(&task).await?;
        let token = f.backend.token(&task.id).ok_or("no token")?;
        let listed = f
            .client
            .get(f.url("/runtime/tasks"))
            .bearer_auth(token.expose_secret())
            .header("x-forwarded-for", KIM)
            .send()
            .await?;
        let status = listed.status();
        let body: Value = listed.json().await?;
        assert_eq!(status, 200, "{body}");
        Ok(())
    })
    .await
}
