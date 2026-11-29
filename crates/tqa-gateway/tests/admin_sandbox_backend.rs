//! GW-I-404: `/api/v1/admin/sandbox-backend` (ADR-0006's amendment of 29 Nov 2026): where new workspaces run, each
//! backend's readiness and the workspaces on each; the choice is saved only for a backend that can start sandboxes,
//! with the version read, audited, replayed for its key, and it decides where the next new workspace runs.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{BESIDE_DOCKER, Fixture, TestResult};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PATH: &str = "/api/v1/admin/sandbox-backend";

async fn call(
    f: &Fixture,
    cookie: &str,
    method: Method,
    (path, body, key): (&str, Option<Value>, Option<&str>),
) -> Result<(u16, Value)> {
    let mut request = f
        .client
        .request(method, f.url(path))
        .header("origin", f.origin())
        .header("cookie", cookie);
    if let Some(body) = body {
        request = request.json(&body);
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key);
    }
    let response = request.send().await?;
    let status = response.status().as_u16();
    Ok((status, response.json().await.unwrap_or(Value::Null)))
}

async fn put(f: &Fixture, cookie: &str, body: Value) -> Result<(u16, Value)> {
    call(f, cookie, Method::PUT, (PATH, Some(body), None)).await
}

fn beside() -> String {
    format!(
        "{BESIDE_DOCKER}\n[firecracker]\nvmm_image='sha256:{}'\n",
        "b".repeat(64)
    )
}

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_404_without_microvms_only_docker_can_be_chosen(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (_, member) = f.member("member@example.invalid").await?;
        let (status, _) = call(f, &member, Method::GET, (PATH, None, None)).await?;
        assert_eq!(status, 403);
        let (status, view) = call(f, &admin, Method::GET, (PATH, None, None)).await?;
        assert_eq!(status, 200, "{view}");
        assert_eq!(view["default"], "docker");
        assert_eq!(view["chosen"], Value::Null);
        assert_eq!(view["configured"], "docker");
        assert_eq!(view["version"], 0);
        assert_eq!(view["docker"], json!({"ready": true, "reason": null}));
        assert_eq!(
            view["firecracker"],
            json!({"ready": false, "reason": "not_configured"})
        );
        assert_eq!(view["environments"], json!([]));
        assert_eq!(view["workspaces"], json!({"docker": 0, "firecracker": 0}));
        // MicroVMs that aren't set up can't be chosen; nothing is saved or audited.
        let (status, refused) =
            put(f, &admin, json!({"default": "firecracker", "version": 0})).await?;
        assert_eq!(status, 409, "{refused}");
        assert_eq!(refused["error"]["code"], "backend_not_ready");
        let (status, _) = put(f, &member, json!({"default": "docker", "version": 0})).await?;
        assert_eq!(status, 403);
        // No microVMs: nothing to build them with.
        let rootfs = format!("{PATH}/rootfs");
        let (status, refused) = call(f, &admin, Method::POST, (&rootfs, None, None)).await?;
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &json!("backend_not_ready"))
        );
        let (status, _) = call(f, &member, Method::POST, (&rootfs, None, None)).await?;
        assert_eq!(status, 403);
        let audited: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM admin_audit WHERE area='sandboxes' AND item='backend'",
        )
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(audited, 0);
        Ok(())
    })
    .await
}

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_404_a_ready_backend_is_chosen_with_its_version_and_the_next_workspace_runs_there(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &beside(), async |f| {
        let (_, admin) = f.admin().await?;
        let (status, view) = call(f, &admin, Method::GET, (PATH, None, None)).await?;
        assert_eq!(status, 200, "{view}");
        assert_eq!(view["firecracker"], json!({"ready": true, "reason": null}));
        // The fixture's environments have no microVM root filesystem to read.
        assert!(
            view["environments"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .all(|item| item["rootfs"] == "unknown" || item["rootfs"] == "missing")
            }),
            "{view}"
        );

        let body = json!({"default": "firecracker", "version": 0});
        let (status, chosen) = call(
            f,
            &admin,
            Method::PUT,
            (PATH, Some(body.clone()), Some("choose-vm")),
        )
        .await?;
        assert_eq!(status, 200, "{chosen}");
        assert_eq!(chosen["default"], "firecracker");
        assert_eq!(chosen["chosen"], "firecracker");
        assert_eq!(chosen["configured"], "docker");
        assert_eq!(chosen["version"], 1);
        // The same key and body answer the same, and write nothing more.
        let (status, replayed) = call(
            f,
            &admin,
            Method::PUT,
            (PATH, Some(body), Some("choose-vm")),
        )
        .await?;
        assert_eq!((status, &replayed), (200, &chosen));
        // A stale version, an unknown backend and an unknown field are refused.
        let (status, stale) = put(f, &admin, json!({"default": "docker", "version": 0})).await?;
        assert_eq!((status, &stale["error"]["code"]), (409, &json!("conflict")));
        let (status, unknown) = put(f, &admin, json!({"default": "kata", "version": 1})).await?;
        assert_eq!(status, 400, "{unknown}");
        let (status, _) = put(
            f,
            &admin,
            json!({"default": "docker", "version": 1, "x": 1}),
        )
        .await?;
        assert_eq!(status, 400);
        // A body without the choice never clears it: refused, naming the field.
        let (status, missing) = put(f, &admin, json!({"version": 1})).await?;
        assert_eq!(status, 400, "{missing}");
        assert_eq!(
            missing["error"]["details"][0]["field"], "default",
            "{missing}"
        );

        // The next new workspace runs in a microVM, and the count says so.
        let (status, workspace) = call(
            f,
            &admin,
            Method::POST,
            ("/api/v1/workspaces", Some(json!({"name": "VM"})), None),
        )
        .await?;
        assert_eq!(status, 201, "{workspace}");
        let backend: Option<String> =
            sqlx::query_scalar("SELECT backend FROM workspaces WHERE id=$1::uuid")
                .bind(workspace["id"].as_str().ok_or("id")?)
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(backend.as_deref(), Some("firecracker"));
        let (_, view) = call(f, &admin, Method::GET, (PATH, None, None)).await?;
        assert_eq!(view["workspaces"], json!({"docker": 0, "firecracker": 1}));

        // Builds are asked for; the answer is the page's view, accepted.
        let (status, asked) = call(
            f,
            &admin,
            Method::POST,
            (&format!("{PATH}/rootfs"), None, None),
        )
        .await?;
        assert_eq!(status, 202, "{asked}");
        assert_eq!(asked["default"], "firecracker");

        // Back to following the configuration.
        let (status, configured) = put(f, &admin, json!({"default": null, "version": 1})).await?;
        assert_eq!(status, 200, "{configured}");
        assert_eq!(configured["default"], "docker");
        assert_eq!(configured["chosen"], Value::Null);
        assert_eq!(configured["version"], 2);
        let audited: Vec<(i64, i64, bool)> = sqlx::query_as(
            "SELECT before_version, after_version, value_hash_changed FROM admin_audit \
             WHERE area='sandboxes' AND item='backend' AND action='replace' ORDER BY after_version",
        )
        .fetch_all(&f.pool)
        .await?;
        assert_eq!(audited, [(0, 1, true), (1, 2, true)]);
        Ok(())
    })
    .await
}
