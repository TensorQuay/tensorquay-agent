//! GW-I-403: where a workspace's tasks run (ADR-0006's amendment of 29 Nov 2026). A new workspace takes the
//! administrators' choice, else the configured backend, and keeps it; a task runs on its workspace's backend; a fork
//! takes its source's; a Desktop task runs only in Docker (a new Desktop workspace is a Docker one, and a microVM
//! workspace refuses it); and an upgrade gives every workspace a backend: its tasks', else the configured one.
//! GW-I-743: a task whose files are in a microVM can't be switched to a Desktop either, and one that was says so.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{BESIDE_DOCKER, Fixture, TestResult};

/// The microVMs beside Docker, so a microVM workspace can be made (the fixture's one engine serves both).
fn beside() -> String {
    format!(
        "{BESIDE_DOCKER}\n[firecracker]\nvmm_image='sha256:{}'\n",
        "b".repeat(64)
    )
}
use tqa_gateway::MIGRATOR;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

async fn send(
    f: &Fixture,
    cookie: &str,
    method: Method,
    path: &str,
    (body, key): (Option<Value>, Option<&str>),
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
    let text = response.text().await?;
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

async fn workspace(f: &Fixture, cookie: &str, name: &str) -> Result<String> {
    let (status, body) = send(
        f,
        cookie,
        Method::POST,
        "/api/v1/workspaces",
        (Some(json!({"name": name})), None),
    )
    .await?;
    assert_eq!(status, 201, "{body}");
    Ok(body["id"].as_str().ok_or("id")?.to_owned())
}

async fn task(f: &Fixture, cookie: &str, key: &str, body: Value) -> Result<(u16, Value)> {
    send(
        f,
        cookie,
        Method::POST,
        "/api/v1/conversations",
        (Some(body), Some(key)),
    )
    .await
}

async fn workspace_backend(f: &Fixture, id: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT backend FROM workspaces WHERE id=$1::uuid")
            .bind(id)
            .fetch_one(&f.pool)
            .await?,
    )
}

async fn task_backend(f: &Fixture, id: &str) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT backend FROM conversations WHERE id=$1::uuid")
            .bind(id)
            .fetch_one(&f.pool)
            .await?,
    )
}

/// What the administrators chose for new workspaces (Settings › Environments writes the same row).
async fn choose(f: &Fixture, backend: Option<&str>) -> TestResult {
    sqlx::query(
        "UPDATE sandbox_backend_settings SET default_backend=$1, version=version+1 WHERE id=1",
    )
    .bind(backend)
    .execute(&f.pool)
    .await?;
    Ok(())
}

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_403_new_workspaces_take_the_chosen_backend_and_keep_it(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &beside(), async |f| {
        let (_, cookie) = f.admin().await?;
        // Nothing chosen: the configured backend (the fixture's is Docker).
        let docker = workspace(f, &cookie, "Before").await?;
        assert_eq!(
            workspace_backend(f, &docker).await?.as_deref(),
            Some("docker")
        );

        choose(f, Some("firecracker")).await?;
        let vm = workspace(f, &cookie, "After").await?;
        assert_eq!(
            workspace_backend(f, &vm).await?.as_deref(),
            Some("firecracker")
        );
        // A task's own new workspace takes the choice too, and the task runs on it.
        let (status, own) = task(
            f,
            &cookie,
            "own",
            json!({"title": "Own", "model_route": "local"}),
        )
        .await?;
        assert_eq!(status, 201, "{own}");
        let own = own["id"].as_str().ok_or("id")?;
        assert_eq!(task_backend(f, own).await?, "firecracker");
        assert_eq!(
            workspace_backend(f, own).await?.as_deref(),
            Some("firecracker")
        );
        // No folder is made on the host for a microVM workspace: its image comes with its first sandbox.
        let root = f.config_storage_root().join("workspaces");
        assert!(!root.join(&vm).exists());
        assert!(!root.join(own).exists());
        assert!(root.join(&docker).is_dir());

        // An existing workspace keeps its backend after the choice changed: its task runs where it does.
        let (status, on_docker) = task(
            f,
            &cookie,
            "on-docker",
            json!({"title": "On Docker", "model_route": "local", "workspace_id": docker}),
        )
        .await?;
        assert_eq!(status, 201, "{on_docker}");
        assert_eq!(
            task_backend(f, on_docker["id"].as_str().ok_or("id")?).await?,
            "docker"
        );

        // A fork takes its source's, whatever is chosen now.
        choose(f, Some("docker")).await?;
        let (status, fork) = send(
            f,
            &cookie,
            Method::POST,
            &format!("/api/v1/workspaces/{vm}/fork"),
            (Some(json!({"name": "Fork"})), None),
        )
        .await?;
        assert_eq!(status, 202, "{fork}");
        let fork = fork["id"].as_str().ok_or("id")?;
        assert_eq!(
            workspace_backend(f, fork).await?.as_deref(),
            Some("firecracker")
        );
        assert!(!root.join(fork).exists());

        // Back to nothing chosen: the configured backend again.
        choose(f, None).await?;
        let later = workspace(f, &cookie, "Later").await?;
        assert_eq!(
            workspace_backend(f, &later).await?.as_deref(),
            Some("docker")
        );
        Ok(())
    })
    .await
}

/// A workstation and a Desktop, with the microVMs beside Docker.
fn with_a_desktop() -> String {
    let image = format!("sha256:{}", "d".repeat(64));
    format!(
        "[[templates]]\nname='workstation'\ndisplay_name='Workstation'\nimage='{image}'\ncapabilities=['shell']\n\
         default=true\n[[templates]]\nname='desktop'\ndisplay_name='Desktop'\nimage='{image}'\n\
         capabilities=['shell','browser','desktop']\n{}",
        beside()
    )
}

/// What 18.6.5 did right stays (GW-I-743): an environment that an administrator turns into a Desktop while a task's microVM
/// runs is that task's next one only, so its messages go on being taken, and choosing the environment it has is no switch.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_744_a_microvm_that_runs_goes_on_when_its_environment_becomes_a_desktop(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &with_a_desktop(), async |f| {
        let (_, cookie) = f.admin().await?;
        choose(f, Some("firecracker")).await?;
        let body = json!({"title": "vm", "model_route": "local", "template": "workstation"});
        let (status, made) = task(f, &cookie, "vm", body).await?;
        assert_eq!(status, 201, "{made}");
        let vm = made["id"].as_str().ok_or("id")?.to_owned();
        assert_eq!(task_backend(f, &vm).await?, "firecracker");
        // The administrator's edit: the environment the task has is a Desktop from now on.
        sqlx::query("UPDATE templates SET capabilities=array_append(capabilities,'desktop') WHERE name='workstation'")
            .execute(&f.pool)
            .await?;
        let says = async |key: &str| {
            let path = format!("/api/v1/conversations/{vm}/messages");
            let body = json!({"text": "Go on"});
            send(f, &cookie, Method::POST, &path, (Some(body), Some(key))).await
        };
        let phase = async |phase: &str| {
            sqlx::query("DELETE FROM sandbox_instances WHERE conversation_id=$1::uuid")
                .bind(&vm)
                .execute(&f.pool)
                .await?;
            sqlx::query("INSERT INTO sandbox_instances (conversation_id,sandbox_id,phase) VALUES ($1::uuid,'vm-1',$2)")
                .bind(&vm)
                .bind(phase)
                .execute(&f.pool)
                .await
        };
        for running in ["live", "starting"] {
            phase(running).await?;
            let (_, taken) = says(running).await?;
            assert_ne!(
                taken["error"]["code"], "desktop_needs_docker",
                "{running}: {taken}"
            );
        }
        // The one it has already: no switch, so nothing to refuse, as before.
        sqlx::query("DELETE FROM sandbox_instances").execute(&f.pool).await?;
        sqlx::query("DELETE FROM idempotency").execute(&f.pool).await?;
        let path = format!("/api/v1/conversations/{vm}/environment");
        let same = json!({"template": "workstation"});
        let (status, kept) =
            send(f, &cookie, Method::PUT, &path, (Some(same), Some("same"))).await?;
        assert_eq!((status, &kept["template"]), (200, &json!("workstation")), "{kept}");
        // Its next start would be a Desktop: without one that runs, the message says so.
        let (status, refused) = says("asleep").await?;
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &json!("desktop_needs_docker"))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-743
/// Found on 29 Dec 2026 on an installation in use: such a task could be switched to a Desktop, and every message to it then
/// failed as its environment started, with the advice to send it again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_743_a_task_in_a_microvm_is_not_switched_to_a_desktop(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &with_a_desktop(), async |f| {
        let (_, cookie) = f.admin().await?;
        let new = async |name: &str| -> Result<String> {
            let body = json!({"title": name, "model_route": "local", "template": "workstation"});
            let (status, made) = task(f, &cookie, name, body).await?;
            assert_eq!(status, 201, "{made}");
            Ok(made["id"].as_str().ok_or("id")?.to_owned())
        };
        let switch = async |id: &str, to: &str, key: &str| {
            let path = format!("/api/v1/conversations/{id}/environment");
            let body = json!({"template": to});
            send(f, &cookie, Method::PUT, &path, (Some(body), Some(key))).await
        };
        let says = async |id: &str, key: &str| {
            let path = format!("/api/v1/conversations/{id}/messages");
            let body = json!({"text": "Open the page"});
            send(f, &cookie, Method::POST, &path, (Some(body), Some(key))).await
        };
        let docker = new("docker").await?;
        choose(f, Some("firecracker")).await?;
        let vm = new("vm").await?;
        assert_eq!(task_backend(f, &vm).await?, "firecracker");

        let (status, refused) = switch(&vm, "desktop", "one").await?;
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &json!("desktop_needs_docker"))
        );
        let path = format!("/api/v1/conversations/{vm}");
        let (_, record) = send(f, &cookie, Method::GET, &path, (None, None)).await?;
        assert_eq!(record["template"], "workstation", "{record}");
        let (status, switched) = switch(&docker, "desktop", "two").await?;
        assert_eq!(status, 200, "control: {switched}");

        // One that was switched before this version: its message is refused with the reason, and nothing of it is kept.
        sqlx::query("UPDATE conversations SET template='desktop' WHERE id=$1::uuid")
            .bind(&vm)
            .execute(&f.pool)
            .await?;
        let (status, refused) = says(&vm, "three").await?;
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &json!("desktop_needs_docker"))
        );
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM idempotency WHERE key='three'")
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(kept, 0);
        // Back to an environment that runs there, and the task goes on.
        let (status, back) = switch(&vm, "workstation", "four").await?;
        assert_eq!(status, 200, "{back}");
        let (_, taken) = says(&vm, "five").await?;
        assert_ne!(taken["error"]["code"], "desktop_needs_docker", "{taken}");
        Ok(())
    })
    .await
}

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_403_a_desktop_task_runs_only_in_docker(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &with_a_desktop(), async |f| {
        let (_, cookie) = f.admin().await?;
        choose(f, Some("firecracker")).await?;

        // The Desktop never needs a microVM root filesystem: it isn't among the environments microVMs build.
        let (status, view) = send(
            f,
            &cookie,
            Method::GET,
            "/api/v1/admin/sandbox-backend",
            (None, None),
        )
        .await?;
        assert_eq!(status, 200, "{view}");
        let names: Vec<&str> = view["environments"]
            .as_array()
            .ok_or("environments")?
            .iter()
            .filter_map(|item| item["name"].as_str())
            .collect();
        assert_eq!(names, ["workstation"], "{view}");
        // A new Desktop workspace is a Docker one, whatever is chosen.
        let (status, desktop) = task(
            f,
            &cookie,
            "desktop",
            json!({"title": "Desktop", "model_route": "local", "template": "desktop"}),
        )
        .await?;
        assert_eq!(status, 201, "{desktop}");
        let desktop = desktop["id"].as_str().ok_or("id")?;
        assert_eq!(task_backend(f, desktop).await?, "docker");
        assert_eq!(workspace_backend(f, desktop).await?.as_deref(), Some("docker"));

        // A Desktop task on a microVM workspace is refused before anything starts, and leaves nothing behind.
        let vm = workspace(f, &cookie, "Files").await?;
        let before: i64 = sqlx::query_scalar("SELECT count(*) FROM conversations")
            .fetch_one(&f.pool)
            .await?;
        let (status, refused) = task(
            f,
            &cookie,
            "desktop-on-vm",
            json!({"title": "Desktop", "model_route": "local", "template": "desktop", "workspace_id": vm}),
        )
        .await?;
        assert_eq!(status, 409, "{refused}");
        assert_eq!(refused["error"]["code"], "desktop_needs_docker", "{refused}");
        let after: i64 = sqlx::query_scalar("SELECT count(*) FROM conversations")
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(before, after);

        // Any other environment runs on that workspace.
        let (status, other) = task(
            f,
            &cookie,
            "other-on-vm",
            json!({"title": "Other", "model_route": "local", "workspace_id": vm}),
        )
        .await?;
        assert_eq!(status, 201, "{other}");
        assert_eq!(task_backend(f, other["id"].as_str().ok_or("id")?).await?, "firecracker");
        Ok(())
    })
    .await
}

#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_403_a_choice_that_cant_start_now_places_new_workspaces_where_they_can(
    pool: PgPool,
) -> TestResult {
    // MicroVMs chosen, but not set up here (no [firecracker] section): a workspace keeps its backend for good, so a new
    // one goes where its tasks can start, Docker, rather than where none ever would.
    support::run(pool, async |f| {
        let (_, cookie) = f.admin().await?;
        choose(f, Some("firecracker")).await?;
        let placed = workspace(f, &cookie, "Placed").await?;
        assert_eq!(
            workspace_backend(f, &placed).await?.as_deref(),
            Some("docker")
        );
        let (status, own) = task(
            f,
            &cookie,
            "placed-task",
            json!({"title": "Own", "model_route": "local"}),
        )
        .await?;
        assert_eq!(status, 201, "{own}");
        assert_eq!(
            task_backend(f, own["id"].as_str().ok_or("id")?).await?,
            "docker"
        );
        Ok(())
    })
    .await
}

#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_403_an_upgrade_gives_every_workspace_a_backend(pool: PgPool) -> TestResult {
    support::require_database()?;
    MIGRATOR.run_to(111, &pool).await?;
    let (owner, used, unused) = (
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
    );
    sqlx::query("INSERT INTO users (id, email, password_hash, role) VALUES ($1, 'upgrade@example.invalid', 'fixture-hash', 'admin')")
        .bind(owner)
        .execute(&pool)
        .await?;
    for workspace in [used, unused] {
        sqlx::query("INSERT INTO workspaces (id, owner_id, name) VALUES ($1, $2, 'W')")
            .bind(workspace)
            .bind(owner)
            .execute(&pool)
            .await?;
    }
    // The used workspace's task ran in a microVM: an install's tasks all record its one backend.
    sqlx::query("INSERT INTO conversations (id, owner_id, title, model_route, backend, workspace_id) VALUES ($1, $2, 'T', 'local', 'firecracker', $3)")
        .bind(uuid::Uuid::now_v7())
        .bind(owner)
        .bind(used)
        .execute(&pool)
        .await?;
    MIGRATOR.run(&pool).await?;
    let backend = async |id: uuid::Uuid| -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT backend FROM workspaces WHERE id=$1")
                .bind(id)
                .fetch_one(&pool)
                .await?,
        )
    };
    assert_eq!(backend(used).await?.as_deref(), Some("firecracker"));
    // Only the configuration knows where an unused one ran: the gateway's start fills it.
    assert_eq!(backend(unused).await?, None);
    let chosen: Option<String> =
        sqlx::query_scalar("SELECT default_backend FROM sandbox_backend_settings WHERE id=1")
            .fetch_one(&pool)
            .await?;
    assert_eq!(chosen, None);
    // The gateway closes the pool when it stops, so its start's fill is read while it runs.
    support::run(pool.clone(), async |f| {
        let backend = async |id: uuid::Uuid| -> Result<Option<String>> {
            Ok(
                sqlx::query_scalar("SELECT backend FROM workspaces WHERE id=$1")
                    .bind(id)
                    .fetch_one(&f.pool)
                    .await?,
            )
        };
        assert_eq!(backend(unused).await?.as_deref(), Some("docker"));
        assert_eq!(backend(used).await?.as_deref(), Some("firecracker"));
        Ok(())
    })
    .await
}
