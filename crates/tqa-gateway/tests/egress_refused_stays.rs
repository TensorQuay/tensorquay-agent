//! A site refused to a task stays told (ADR-0035 §3's amendment): the proxy keeps each refusal beside the task's history,
//! by run, host, port and reason, and whoever may read the task's events reads them after a reload.
//! - GW-I-721: a refusal through the real proxy is one row, however often it is tried; another port, run or reason is
//!   another; the refused program never waits for the database.
//! - GW-I-722: who may read them, the pages, and the bound of a run.
//! - GW-I-723: a key over plain http is told like every other refusal, and never with its placeholder.
//! - GW-I-724: the rows go with the task's history.
//! - GW-I-725: the host is the one the program asked for, never an address the gateway resolved.
//! - GW-I-751: a site tried again while the list is read stands in no page twice.
#[path = "support/keyed.rs"]
mod keyed;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};
use support::{Fixture, TestResult, call};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tqa_types::{ConversationId, ErrorCode, Event, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CONFIG: &str = "[limits]\nio_timeout=2\n[egress]\nlisten='127.0.0.1:3128'\n\
    [[egress.allow]]\nhost='git.corp.test'\nports=[443]\n";

/// `git.corp.test` is on the list and points into a private network.
fn resolver() -> Result<Arc<keyed::Resolver>> {
    Ok(Arc::new(keyed::Resolver {
        names: HashMap::from([("git.corp.test".to_owned(), "10.1.2.3:443".parse()?)]),
        servers: HashMap::new(),
    }))
}

/// Everything the proxy answers a CONNECT for `authority`; `bearer` names the sandbox where two share an address.
async fn connect(proxy: SocketAddr, authority: &str, bearer: Option<&str>) -> Result<String> {
    let credential = bearer.map_or_else(String::new, |token| {
        format!("Proxy-Authorization: Bearer {token}\r\n")
    });
    let mut socket = tokio::net::TcpStream::connect(proxy).await?;
    socket
        .write_all(format!("CONNECT {authority} HTTP/1.1\r\n{credential}\r\n").as_bytes())
        .await?;
    let mut answer = Vec::new();
    tokio::time::timeout(support::liveness(), socket.read_to_end(&mut answer)).await??;
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

async fn refused(proxy: SocketAddr, authority: &str) -> TestResult {
    let answer = connect(proxy, authority, None).await?;
    assert!(answer.starts_with("HTTP/1.1 403"), "{authority}: {answer}");
    Ok(())
}

fn path(id: &ConversationId) -> String {
    format!("/api/v1/conversations/{id}/egress-refusals")
}

async fn read(f: &Fixture, id: &ConversationId, cookie: &str) -> Result<Value> {
    let (status, page) = call(f, Method::GET, &path(id), cookie, (None, None)).await?;
    assert_eq!(status, 200, "the task's refused sites: {page}");
    Ok(page)
}

/// The page once it holds `count` rows: a row is written after the 403 went out.
async fn until(f: &Fixture, id: &ConversationId, cookie: &str, count: usize) -> Result<Value> {
    let page = keyed::page_until(f, &path(id), cookie, |page| {
        page["items"]
            .as_array()
            .is_some_and(|items| items.len() >= count)
    })
    .await?;
    assert_eq!(
        page["items"].as_array().map(Vec::len),
        Some(count),
        "{page}"
    );
    Ok(page)
}

/// A page's rows as (run, host, port, reason), sorted.
fn rows(page: &Value) -> Vec<(Option<String>, String, u64, String)> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut rows: Vec<_> = page["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            (
                item["run_id"].as_str().map(str::to_owned),
                text(&item["host"]),
                item["port"].as_u64().unwrap_or_default(),
                text(&item["reason"]),
            )
        })
        .collect();
    rows.sort();
    rows
}

fn row(
    run: Option<&str>,
    host: &str,
    port: u64,
    reason: &str,
) -> (Option<String>, String, u64, String) {
    (
        run.map(str::to_owned),
        host.to_owned(),
        port,
        reason.to_owned(),
    )
}

async fn begin(f: &Fixture, id: &ConversationId, sequence: u64, run: &str) -> TestResult {
    f.gateway
        .events()
        .append(id, support::started(sequence, run)?)
        .await?;
    Ok(())
}

async fn complete(f: &Fixture, id: &ConversationId, sequence: u64, run: &str) -> TestResult {
    let frame = ServerFrame::Event {
        seq: sequence.into(),
        run_id: Some(run.parse()?),
        step: None,
        ts: "2026-01-01T00:00:01Z".into(),
        event: Event::RunCompleted {
            run_id: run.parse()?,
        },
    };
    f.gateway.events().append(id, frame).await?;
    Ok(())
}

// TEST: GW-I-721
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_721_a_refused_site_is_one_row_for_each_run_port_and_reason(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (proxy, _task) = f.egress(resolver()?).await?;
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let _runtime = f.runtime(&task).await?;
        assert_eq!(
            read(f, &task.id, &cookie).await?["items"],
            json!([]),
            "nothing refused yet"
        );

        // A process left behind, with no run open.
        refused(proxy, "pypi.test:443").await?;
        until(f, &task.id, &cookie, 1).await?;
        // Two at once, then again: one row of the run.
        begin(f, &task.id, 1, "run-1").await?;
        let (one, two) = tokio::join!(
            refused(proxy, "pypi.test:443"),
            refused(proxy, "pypi.test:443")
        );
        one?;
        two?;
        refused(proxy, "pypi.test:443").await?;
        refused(proxy, "pypi.test:8443").await?;
        // On the list, but in a private network: another reason.
        refused(proxy, "git.corp.test:443").await?;
        until(f, &task.id, &cookie, 4).await?;
        // The next run, within the same minute: its own turn says it too.
        complete(f, &task.id, 2, "run-1").await?;
        begin(f, &task.id, 3, "run-2").await?;
        refused(proxy, "pypi.test:443").await?;
        let page = until(f, &task.id, &cookie, 5).await?;
        assert_eq!(
            rows(&page),
            [
                row(None, "pypi.test", 443, "not_listed"),
                row(Some("run-1"), "git.corp.test", 443, "private"),
                row(Some("run-1"), "pypi.test", 443, "not_listed"),
                row(Some("run-1"), "pypi.test", 8443, "not_listed"),
                row(Some("run-2"), "pypi.test", 443, "not_listed"),
            ],
            "{page}"
        );
        assert_eq!(page["more"], false, "{page}");
        Ok(())
    })
    .await
}

// TEST: GW-I-721
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_721_the_403_never_waits_for_the_row_and_the_open_page_is_told_without_it(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (proxy, _task) = f.egress(resolver()?).await?;
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let _runtime = f.runtime(&task).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        // Nothing can be written to the table for as long as this stands.
        let mut held = f.pool.begin().await?;
        sqlx::query("LOCK TABLE egress_refusals IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *held)
            .await?;
        let asked = std::time::Instant::now();
        refused(proxy, "pypi.test:443").await?;
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "the program waited {:?}",
            asked.elapsed()
        );
        tokio::time::timeout(support::liveness(), async {
            loop {
                if let (
                    _,
                    ServerFrame::Error {
                        code: ErrorCode::EgressDenied,
                        target: Some(target),
                        ..
                    },
                ) = stream.next().await?
                {
                    assert_eq!((target.host(), target.port()), ("pypi.test", 443));
                    return Ok::<_, Box<dyn std::error::Error>>(());
                }
            }
        })
        .await??;
        held.rollback().await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-722
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_722_who_may_read_the_task_reads_its_refused_sites_in_pages_up_to_a_runs_bound(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (proxy, _task) = f.egress(resolver()?).await?;
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let _runtime = f.runtime(&task).await?;
        begin(f, &task.id, 1, "run-1").await?;
        // Fifty different ones are all kept, and nothing says that there were more.
        for port in 1001..=1050 {
            refused(proxy, &format!("scan.test:{port}")).await?;
        }
        let page = until(f, &task.id, &cookie, 50).await?;
        assert_eq!(page["more"], false, "{page}");
        // The next ones aren't, and that is said.
        for port in 1051..=1053 {
            refused(proxy, &format!("scan.test:{port}")).await?;
        }
        let page =
            keyed::page_until(f, &path(&task.id), &cookie, |page| page["more"] == true).await?;
        assert_eq!(page["items"].as_array().map(Vec::len), Some(50), "{page}");
        // Another run has a bound of its own.
        complete(f, &task.id, 2, "run-1").await?;
        begin(f, &task.id, 3, "run-2").await?;
        refused(proxy, "scan.test:1001").await?;
        // More than a page holds unless it is asked for more.
        let page = keyed::page_until(
            f,
            &format!("{}?limit=100", path(&task.id)),
            &cookie,
            |page| page["items"].as_array().map(Vec::len) == Some(51),
        )
        .await?;
        assert_eq!(
            page["items"][0]["run_id"], "run-2",
            "the newest first: {page}"
        );

        // In pages: every row once.
        let (mut seen, mut before) = (Vec::new(), String::new());
        loop {
            let (status, page) = call(
                f,
                Method::GET,
                &format!("{}?limit=20{before}", path(&task.id)),
                &cookie,
                (None, None),
            )
            .await?;
            assert_eq!(status, 200, "{page}");
            seen.extend(rows(&page));
            let Some(next) = page["next"].as_str() else {
                break;
            };
            before = format!("&before={next}");
        }
        assert_eq!(seen.len(), 51);
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 51, "no row twice");

        // As the task's events answer: forbidden to anyone else, not found for no task.
        let (_, member) = f.member("teammate@example.invalid").await?;
        assert_eq!(
            call(f, Method::GET, &path(&task.id), &member, (None, None))
                .await?
                .0,
            403
        );
        let unknown: ConversationId = uuid::Uuid::now_v7().to_string().parse()?;
        assert_eq!(
            call(f, Method::GET, &path(&unknown), &cookie, (None, None))
                .await?
                .0,
            404
        );
        assert_eq!(
            call(
                f,
                Method::GET,
                &format!("{}?limit=0", path(&task.id)),
                &cookie,
                (None, None)
            )
            .await?
            .0,
            400
        );
        Ok(())
    })
    .await
}

/// A page's ports in the order it gives them.
fn ports(page: &Value) -> Vec<u64> {
    let items = page["items"].as_array().into_iter().flatten();
    items.filter_map(|item| item["port"].as_u64()).collect()
}

// TEST: GW-I-751
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_751_a_site_tried_again_while_the_list_is_read_stands_in_no_page_twice(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (proxy, _task) = f.egress(resolver()?).await?;
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let _runtime = f.runtime(&task).await?;
        begin(f, &task.id, 1, "run-1").await?;
        // Six sites, each kept before the next is tried, so their first times follow one another.
        for (kept, port) in (2001..=2006_u16).enumerate() {
            refused(proxy, &format!("scan.test:{port}")).await?;
            until(f, &task.id, &cookie, kept + 1).await?;
        }
        let two = format!("{}?limit=2", path(&task.id));
        let (status, first) = call(f, Method::GET, &two, &cookie, (None, None)).await?;
        assert_eq!((status, ports(&first)), (200, vec![2006, 2005]), "{first}");
        // The site that ends the first page is tried again before the next page is asked for. Its last time moves a
        // minute after the first try, or as here through a proxy that started since: the minute is in its memory.
        let (again, _other) = f.egress(resolver()?).await?;
        let (ended, was) = (
            first["items"][1]["id"].clone(),
            first["items"][1]["last_at"].clone(),
        );
        refused(again, "scan.test:2005").await?;
        keyed::page_until(f, &path(&task.id), &cookie, |page| {
            let mut items = page["items"].as_array().into_iter().flatten();
            items.any(|item| item["id"] == ended && item["last_at"] != was)
        })
        .await?;
        let (mut seen, mut next) = (ports(&first), first["next"].as_str().map(str::to_owned));
        while let Some(before) = next {
            let (status, page) = call(
                f,
                Method::GET,
                &format!("{two}&before={before}"),
                &cookie,
                (None, None),
            )
            .await?;
            assert_eq!(status, 200, "{page}");
            assert!(seen.len() <= 6, "the pages never end: {seen:?}");
            seen.extend(ports(&page));
            next = page["next"].as_str().map(str::to_owned);
        }
        // Every site once, in the order they stood in before one was tried again.
        assert_eq!(seen, vec![2006, 2005, 2004, 2003, 2002, 2001]);
        Ok(())
    })
    .await
}

// TEST: GW-I-723
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_723_a_key_over_plain_http_is_told_to_the_page_and_kept_without_its_placeholder(
    pool: PgPool,
) -> TestResult {
    let hosts = keyed::hosts().await?;
    support::run_configured(pool, None, &keyed::config(5), async |f| {
        let run = keyed::keyed_run(f, &hosts).await?;
        let id: ConversationId = run.conversation.parse()?;
        let mut stream = f.stream(&id, &run.owner.1, 1).await?;
        let mut socket = tokio::net::TcpStream::connect(run.proxy).await?;
        socket
            .write_all(
                format!(
                    "GET http://{host}:443/v1 HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {}\r\n\r\n",
                    run.placeholder,
                    host = keyed::HOST
                )
                .as_bytes(),
            )
            .await?;
        let mut answer = String::new();
        tokio::time::timeout(support::liveness(), socket.read_to_string(&mut answer))
            .await
            .map_err(|_| "the program got no answer")??;
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        // The open page is told, as for every other refusal.
        let told = async {
            loop {
                let (_, frame) = stream.next().await?;
                if matches!(frame, ServerFrame::Error { code: ErrorCode::EgressDenied, .. }) {
                    return Ok::<_, Box<dyn std::error::Error>>(serde_json::to_string(&frame)?);
                }
            }
        }
        .await
        .map_err(|error| format!("the open page was told nothing of a key over plain http: {error}"))?;
        assert!(told.contains(keyed::HOST) && !told.contains("tqa_ph_"), "{told}");
        // And it stays.
        let page = until(f, &id, &run.owner.1, 1).await?;
        assert_eq!(rows(&page), [row(Some("run-1"), keyed::HOST, 443, "key_over_plain_http")]);
        assert!(!page.to_string().contains("tqa_ph_"), "{page}");
        Ok(())
    })
    .await
}

// TEST: GW-I-724
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_724_the_refused_sites_go_with_the_tasks_history_and_only_with_its_own(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        use secrecy::ExposeSecret as _;
        use std::os::unix::fs::PermissionsExt as _;
        f.gateway.purge_hold(true);
        let (proxy, _task) = f.egress(resolver()?).await?;
        let (user, cookie) = f.admin().await?;
        let (gone, stays) = (
            f.conversation(user.id).await?,
            f.conversation(user.id).await?,
        );
        let runtimes = (f.runtime(&gone).await?, f.runtime(&stays).await?);
        for task in [&gone, &stays] {
            // Both runtimes have one address here, so each names itself.
            let token = f.backend.token(&task.id).ok_or("the task's token")?;
            let answer = connect(proxy, "pypi.test:443", Some(token.expose_secret())).await?;
            assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
            until(f, &task.id, &cookie, 1).await?;
        }
        let left = async |id: &ConversationId| -> Result<i64> {
            Ok(
                sqlx::query_scalar("SELECT count(*) FROM egress_refusals WHERE conversation_id=$1")
                    .bind(uuid::Uuid::parse_str(id.as_str())?)
                    .fetch_one(&f.pool)
                    .await?,
            )
        };
        let deleted = format!("/api/v1/conversations/{}", gone.id);
        assert_eq!(
            call(f, Method::DELETE, &deleted, &cookie, (None, None))
                .await?
                .0,
            204
        );
        assert_eq!(
            call(f, Method::GET, &path(&gone.id), &cookie, (None, None))
                .await?
                .0,
            404
        );
        drop(runtimes);
        // Its sandbox gone, as after the teardown (GW-I-182): no backend stands behind the record here.
        sqlx::query("DELETE FROM sandbox_instances WHERE conversation_id=$1::uuid")
            .bind(gone.id.as_str())
            .execute(&f.pool)
            .await?;
        // A purge that stops halfway, at files it can't remove, leaves the rows to the next one.
        let blob = f.config_storage_root().join("blobs").join(gone.id.as_str());
        std::fs::create_dir_all(blob.join("inner"))?;
        std::fs::write(blob.join("inner").join("1"), b"frame")?;
        std::fs::set_permissions(&blob, std::fs::Permissions::from_mode(0o500))?;
        let (mut halfway, mut last) = (false, tqa_gateway::Cycle::default());
        for _ in 0..100 {
            last = f.gateway.purge_now().await?;
            if last.failed == 1 {
                halfway = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        std::fs::set_permissions(&blob, std::fs::Permissions::from_mode(0o700))?;
        assert!(halfway, "no purge stopped at the files: {last:?}");
        assert_eq!(left(&gone.id).await?, 1);
        assert_eq!(f.gateway.purge_now().await?.tasks, 1);
        assert_eq!((left(&gone.id).await?, left(&stays.id).await?), (0, 1));
        Ok(())
    })
    .await
}

// TEST: GW-I-725
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_725_a_refused_site_is_named_as_it_was_asked_for_never_by_the_address_it_resolved_to(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (proxy, _task) = f.egress(resolver()?).await?;
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        let _runtime = f.runtime(&task).await?;
        begin(f, &task.id, 1, "run-1").await?;
        // One site, however it is written; an address stands for itself only because the program typed it.
        for authority in [
            "git.corp.test:443",
            "PyPI.test:443",
            "pypi.test.:443",
            "192.0.2.10:443",
        ] {
            refused(proxy, authority).await?;
        }
        let page = until(f, &task.id, &cookie, 3).await?;
        assert_eq!(
            rows(&page),
            [
                row(Some("run-1"), "192.0.2.10", 443, "not_listed"),
                row(Some("run-1"), "git.corp.test", 443, "private"),
                row(Some("run-1"), "pypi.test", 443, "not_listed"),
            ],
            "{page}"
        );
        assert!(!page.to_string().contains("10.1.2.3"), "{page}");
        Ok(())
    })
    .await
}
