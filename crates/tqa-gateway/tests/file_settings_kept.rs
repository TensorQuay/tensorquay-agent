//! GW-I-699 (ADR-0031 decision 7, ADR-0013 point 6): what only gateway.toml may set for a connector or a decision engine, its
//! own certificate authority and plain `http`, outlives a change made in the settings. Found on 28 Dec 2026 on a real stack:
//! the page says that these settings stay as they are, and every save threw them away, so a server behind the company's own
//! authority was unreachable from then on, after a restart as well.
#[path = "support/fixture.rs"]
mod support;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, call};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CA: &str = "/etc/tqa/inside.pem";
/// One behind an authority of its own, and one on plain `http`, of each kind.
const FILE: &str = "[[connectors]]\nname='inside'\nurl='https://inside.example/mcp'\nca_file='/etc/tqa/inside.pem'\n\
    [[connectors]]\nname='plain'\nurl='http://plain.example/mcp'\ninsecure_http=true\n\
    [[decision_engines]]\nname='inside'\nurl='https://inside.example'\nca_file='/etc/tqa/inside.pem'\n\
    [[decision_engines]]\nname='plain'\nurl='http://plain.example'\ninsecure_http=true\n";
/// Where each kind is administered, its table, and what an earlier version's save did to it.
const KINDS: [(&str, &str, &str); 2] = [
    (
        "/api/v1/admin/connectors",
        "connectors",
        "UPDATE connectors SET document=document-'ca_file'-'insecure_http'",
    ),
    (
        "/api/v1/admin/decision/engines",
        "decision_engines",
        "UPDATE decision_engines SET document=document-'ca_file'-'insecure_http'",
    ),
];

async fn put(f: &Fixture, cookie: &str, path: &str, body: Value) -> Result<(u16, Value)> {
    call(f, Method::PUT, path, cookie, (Some(body), None)).await
}

/// `name` as the settings page gets it.
async fn shown(f: &Fixture, cookie: &str, path: &str, name: &str) -> Result<Value> {
    let (status, body) = call(f, Method::GET, path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().ok_or("items")?;
    let item = items.iter().find(|item| item["name"] == name);
    Ok(item.ok_or("not listed")?.clone())
}

fn reason(body: &Value) -> (Value, Value) {
    let detail = &body["error"]["details"][0];
    (detail["field"].clone(), detail["reason"].clone())
}

// TEST: GW-I-699
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_699_what_only_the_file_sets_outlives_a_change_in_the_settings(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_restarting_with(pool, None, FILE, async |f| {
        let (_, cookie) = f.admin().await?;
        for (path, table, _) in KINDS {
            let (inside, plain) = (format!("{path}/inside"), format!("{path}/plain"));
            // As the page sends it: everything it may change, nothing of the file's own.
            let (status, body) = put(
                f,
                &cookie,
                &inside,
                json!({"url": "https://inside.example/v2", "enabled": false, "version": 1}),
            )
            .await?;
            assert_eq!(
                (status, &body["ca_file"], &body["enabled"]),
                (200, &json!(CA), &json!(false)),
                "{table}: {body}"
            );
            let (status, body) = put(
                f,
                &cookie,
                &plain,
                json!({"url": "http://plain.example/v2", "version": 1}),
            )
            .await?;
            assert_eq!(
                (status, &body["insecure_http"]),
                (200, &json!(true)),
                "{table}: {body}"
            );
            // Plain http was allowed for that address alone.
            let elsewhere = json!({"url": "http://elsewhere.example/v2", "version": 2});
            let (status, body) = put(f, &cookie, &plain, elsewhere).await?;
            assert_eq!(
                (status, &reason(&body).0),
                (400, &json!("url")),
                "{table}: {body}"
            );
            // Nor may a request bring them itself.
            let own =
                json!({"url": "https://inside.example/v2", "ca_file": "/etc/passwd", "version": 2});
            let (status, body) = put(f, &cookie, &inside, own).await?;
            assert_eq!(
                (status, reason(&body)),
                (400, (json!("ca_file"), json!("file_only"))),
                "{table}: {body}"
            );
        }
        f.restart().await?;
        for (path, table, stripped) in KINDS {
            let inside = shown(f, &cookie, path, "inside").await?;
            assert_eq!(
                (&inside["ca_file"], &inside["url"]),
                (&json!(CA), &json!("https://inside.example/v2")),
                "{table}: the change and the file's settings"
            );
            // One that an earlier version stripped gets them back at the next start; the administrator's change stays.
            sqlx::query(stripped).execute(&f.pool).await?;
        }
        f.restart().await?;
        for (path, table, _) in KINDS {
            let inside = shown(f, &cookie, path, "inside").await?;
            assert_eq!(
                (&inside["ca_file"], &inside["url"], &inside["last_set_by"]),
                (
                    &json!(CA),
                    &json!("https://inside.example/v2"),
                    &json!("admin")
                ),
                "{table}"
            );
            let plain = shown(f, &cookie, path, "plain").await?;
            assert_eq!(plain["insecure_http"], json!(true), "{table}: {plain}");
        }
        // Nothing to mend any more: a further start changes nothing.
        let versions = async |f: &Fixture| -> Result<Vec<i64>> {
            Ok(sqlx::query_scalar(
                "SELECT version FROM connectors UNION ALL SELECT version FROM decision_engines",
            )
            .fetch_all(&f.pool)
            .await?)
        };
        let before = versions(f).await?;
        f.restart().await?;
        assert_eq!(versions(f).await?, before);
        Ok(())
    }))
    .await
}
