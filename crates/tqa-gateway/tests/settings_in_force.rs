//! GW-I-469 (ADR-0028): what an administrator saved is in force, also when nobody was there to finish the request. Every
//! settings write commits and then puts the stored settings into effect; a sender that went away in between, or a
//! database that failed at that moment, left the change saved, shown on the page as done, and not in force.

#[path = "support/fixture.rs"]
mod support;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{collections::BTreeSet, net::SocketAddr, time::Duration};
use support::{Fixture, TestResult, call};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// How long a saved change may take to be in force, whatever became of the request that saved it.
const IN_FORCE: Duration = Duration::from_secs(10);

/// Polls `done` every 100 ms until it holds; whether it did `within` the time.
async fn until(
    within: Duration,
    mut done: impl AsyncFnMut() -> Result<bool, Box<dyn std::error::Error>>,
) -> Result<bool, Box<dyn std::error::Error>> {
    let deadline = tokio::time::Instant::now() + within;
    while !done().await? {
        if tokio::time::Instant::now() > deadline {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(true)
}

/// The proxy's status code for a sandbox's CONNECT to `target`.
async fn connect(proxy: SocketAddr, target: &str) -> Result<u16, Box<dyn std::error::Error>> {
    let mut stream =
        tokio::time::timeout(support::liveness(), tokio::net::TcpStream::connect(proxy)).await??;
    stream
        .write_all(format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes())
        .await?;
    let mut reply = vec![0; 256];
    let read = tokio::time::timeout(support::liveness(), stream.read(&mut reply)).await??;
    Ok(std::str::from_utf8(&reply[..read])?
        .split(' ')
        .nth(1)
        .ok_or("no status")?
        .parse()?)
}

/// What the running gateway can't read while this is held, so a saved change waits before it is put into effect. No
/// write of the tests below reads or writes this table.
async fn hold(pool: &PgPool) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
    let mut transaction = pool.begin().await?;
    sqlx::query("LOCK TABLE connectors IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *transaction)
        .await?;
    Ok(transaction)
}

/// A site that a running sandbox reaches through the proxy, allowed by an administrator's rule.
struct Site {
    proxy: SocketAddr,
    target: String,
    rule: String,
    host: String,
    cookie: String,
}

async fn allowed_site(f: &Fixture) -> Result<Site, Box<dyn std::error::Error>> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move { while listener.accept().await.is_ok() {} });
    let (proxy, _task) = f
        .egress(std::sync::Arc::new(tqa_gateway::SystemResolver))
        .await?;
    let (user, cookie) = f.admin().await?;
    let conversation = f.conversation(user.id).await?;
    let _runtime = f.runtime(&conversation).await?;
    let site = Site {
        proxy,
        target: address.to_string(),
        rule: format!("/api/v1/admin/egress/{}", address.ip()),
        host: address.ip().to_string(),
        cookie,
    };
    let ports = Some(json!({"ports": [address.port()]}));
    assert_eq!(
        call(f, Method::PUT, &site.rule, &site.cookie, (ports, None))
            .await?
            .0,
        201
    );
    assert_eq!(connect(site.proxy, &site.target).await?, 200);
    Ok(site)
}

/// The sites an administrator sees on Settings › Internet access.
async fn listed(f: &Fixture, cookie: &str) -> Result<usize, Box<dyn std::error::Error>> {
    let (status, list) = call(f, Method::GET, "/api/v1/admin/egress", cookie, (None, None)).await?;
    assert_eq!(status, 200);
    Ok(list["items"].as_array().ok_or("no items")?.len())
}

// The administrator removes a website and closes the page at once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_469_a_removed_site_is_refused_though_its_sender_went_away(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let site = allowed_site(f).await?;
        let held = hold(&f.pool).await?;
        let request = f
            .client
            .delete(f.url(&format!("{}?version=1", site.rule)))
            .header("origin", f.origin())
            .header("cookie", &site.cookie);
        let sender = tokio::spawn(request.send());
        let saved = until(support::liveness(), async || {
            Ok(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM egress_rules WHERE host=$1")
                    .bind(&site.host)
                    .fetch_one(&f.pool)
                    .await?
                    == 0,
            )
        })
        .await?;
        assert!(saved, "the removal is stored");
        assert!(!sender.is_finished(), "its sender is still waiting");
        sender.abort();
        // The gateway learns that its sender is gone, while what it has to read is still held.
        tokio::time::sleep(Duration::from_millis(500)).await;
        held.rollback().await?;

        assert_eq!(listed(f, &site.cookie).await?, 0, "the page says it's gone");
        let refused = until(IN_FORCE, async || {
            Ok(connect(site.proxy, &site.target).await? == 403)
        })
        .await?;
        assert!(refused, "a sandbox still reaches the site that was removed");
        Ok(())
    })
    .await
}

// The database is too slow just then: the administrator is told of an error, and the row is gone from the page, so there
// is nothing left to press.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_469_a_removed_site_is_refused_though_putting_it_into_effect_failed(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, "[limits]\nio_timeout=2\n", async |f| {
        let site = allowed_site(f).await?;
        let held = hold(&f.pool).await?;
        let removal = format!("{}?version=1", site.rule);
        let (status, _) = call(f, Method::DELETE, &removal, &site.cookie, (None, None)).await?;
        assert!(status >= 500, "the administrator is told: {status}");
        held.rollback().await?;

        assert_eq!(listed(f, &site.cookie).await?, 0, "the page says it's gone");
        let refused = until(IN_FORCE, async || {
            Ok(connect(site.proxy, &site.target).await? == 403)
        })
        .await?;
        assert!(refused, "a sandbox still reaches the site that was removed");
        Ok(())
    })
    .await
}

// Another area, the same way: a model that an administrator took away is no longer offered.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_469_a_removed_model_is_gone_though_putting_it_into_effect_failed(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, "[limits]\nio_timeout=2\n", async |f| {
        let (_, cookie) = f.admin().await?;
        let path = "/api/v1/admin/routes/big";
        let body = json!({"protocol": "openai_chat", "base_url": "https://models.example/v1", "model": "big-1",
            "auth": {"kind": "none"}});
        assert_eq!(
            call(f, Method::PUT, path, &cookie, (Some(body), None)).await?.0,
            201
        );
        let offered = async || -> Result<bool, Box<dyn std::error::Error>> {
            let models: Value = f.get("/api/v1/models", &cookie).await?.json().await?;
            Ok(models["items"]
                .as_array()
                .ok_or("no items")?
                .iter()
                .any(|item| item["name"] == "big"))
        };
        assert!(offered().await?);
        let held = hold(&f.pool).await?;
        let removal = format!("{path}?version=1");
        let (status, _) = call(f, Method::DELETE, &removal, &cookie, (None, None)).await?;
        assert!(status >= 500, "the administrator is told: {status}");
        held.rollback().await?;

        let gone = until(IN_FORCE, async || Ok(!offered().await?)).await?;
        assert!(gone, "the model that was taken away is still offered");
        Ok(())
    })
    .await
}

// The database stays away from the settings for longer than one try: the gateway goes on trying.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_469_a_removed_site_is_refused_after_several_tries_have_failed(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, "[limits]\nio_timeout=1\n", async |f| {
        let site = allowed_site(f).await?;
        let held = hold(&f.pool).await?;
        let removal = format!("{}?version=1", site.rule);
        let (status, _) = call(f, Method::DELETE, &removal, &site.cookie, (None, None)).await?;
        assert!(status >= 500, "the administrator is told: {status}");
        // Long enough for two tries of the gateway's own. PostgreSQL keeps a try that was given up waiting, so each one is
        // counted by its connection, the request's own left out.
        let mut tries: BTreeSet<i32> = BTreeSet::new();
        let before = waiting(f).await?;
        let tried = until(Duration::from_secs(30), async || {
            tries.extend(waiting(f).await?.difference(&before));
            Ok(tries.len() >= 2)
        })
        .await?;
        assert!(tried, "the gateway doesn't try again");
        held.rollback().await?;

        let refused = until(IN_FORCE, async || {
            Ok(connect(site.proxy, &site.target).await? == 403)
        })
        .await?;
        assert!(refused, "a sandbox still reaches the site that was removed");
        Ok(())
    })
    .await
}

// The control: with every change in force the gateway reads one row now and then, never the settings themselves.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_469_settings_in_force_are_not_read_again(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let site = allowed_site(f).await?;
        let held = hold(&f.pool).await?;
        let read = until(Duration::from_secs(12), async || {
            Ok(!waiting(f).await?.is_empty())
        })
        .await?;
        assert!(!read, "the settings are read though nothing changed");
        held.rollback().await?;
        assert_eq!(connect(site.proxy, &site.target).await?, 200);
        Ok(())
    })
    .await
}

/// The connections that wait for what [`hold`] holds.
async fn waiting(f: &Fixture) -> Result<BTreeSet<i32>, Box<dyn std::error::Error>> {
    Ok(sqlx::query_scalar::<_, i32>(
        "SELECT pid FROM pg_locks WHERE NOT granted AND relation = 'connectors'::regclass AND pid IS NOT NULL",
    )
    .fetch_all(&f.pool)
    .await?
    .into_iter()
    .collect())
}
