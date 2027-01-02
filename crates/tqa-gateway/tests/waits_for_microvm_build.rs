//! A task that runs in microVMs waits in the line while its environment's file system is being built,
//! as after every upgrade, instead of being refused; the build's end lets it go by itself (GW-I-745 to GW-I-748). On an
//! installation of microVMs alone the environments stay offered meanwhile (GW-I-750). The fixture's engine builds
//! nothing, so the tests say when a build begins and ends.
//! A helper of a team that waits so is told as such to its person and its lead (GW-I-757).
#[path = "support/fixture.rs"]
mod support;

use async_trait::async_trait;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::{Connection, PgPool};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, atomic::Ordering},
};
use support::{BESIDE_DOCKER, Fixture, TestResult, workspace_link as link};
use tqa_gateway::{CheckOutcome, CheckReason, CheckRequest, MicrovmBuild, TemplateCheck};
use tqa_sandbox::template::secret_files::SecretFiles;
use tqa_types::{ClientFrame, ConversationId, QueueReason, SandboxState};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `microVMs` beside Docker, with `admission` as the line's limits.
fn beside(admission: &str) -> String {
    format!(
        "{BESIDE_DOCKER}\n[admission]\n{admission}\n[firecracker]\nvmm_image='sha256:{}'\n",
        "b".repeat(64)
    )
}

/// `microVMs` alone: here the fixture's engine takes a microVM's sandbox, which beside Docker it refuses.
fn alone(admission: &str) -> String {
    format!(
        "[admission]\n{admission}\n[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n",
        "b".repeat(64)
    )
}

async fn choose(f: &Fixture, backend: &str) -> TestResult {
    sqlx::query(
        "UPDATE sandbox_backend_settings SET default_backend=$1, version=version+1 WHERE id=1",
    )
    .bind(backend)
    .execute(&f.pool)
    .await?;
    Ok(())
}

/// The image a task's environment is pinned to.
async fn image(f: &Fixture, id: &ConversationId) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT template_digest FROM conversations WHERE id=$1::uuid")
            .bind(id.as_str())
            .fetch_one(&f.pool)
            .await?,
    )
}

async fn send(f: &Fixture, cookie: &str, id: &ConversationId, key: &str) -> Result<String> {
    let path = format!("/api/v1/conversations/{id}/messages");
    let response = f
        .action(&path, cookie, Some(key), &json!({ "text": key }))
        .await?;
    assert_eq!(response.status(), 202, "{key}");
    let body: Value = response.json().await?;
    Ok(body["message_id"].as_str().ok_or("message id")?.to_owned())
}

async fn status(f: &Fixture, key: &str) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key=$1")
            .bind(key)
            .fetch_one(&f.pool)
            .await?,
    )
}

/// What the task waits for, as a page that opens now reads it; `None` once it doesn't wait.
async fn waits_for(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Option<QueueReason>> {
    f.gateway.sandboxes().admission_pass_now().await?;
    let stream = f.stream(id, cookie, 0).await?;
    Ok(if stream.initial == SandboxState::Queued {
        stream.initial_reason
    } else {
        None
    })
}

/// Bounded: until a sandbox was asked for the task. No pass is asked for: the gateway must see it by itself.
async fn until_created(f: &Fixture, id: &ConversationId) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while f.backend.creates_of(id) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "the task never got its sandbox")?;
    Ok(())
}

// TEST: GW-I-745
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_745_a_message_waits_for_its_environments_build_and_then_goes(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &alone("slots=1\nper_user=1"), async |f| {
        let (owner, cookie) = f.admin().await?;
        // The host's one place is taken by an idle sandbox: a task that only waits for a build must not have it go.
        let (other, _) = f.member("idle@example.invalid").await?;
        let idle = f.conversation(other.id).await?;
        let _runtime = f.runtime(&idle).await?;
        choose(f, "firecracker").await?;
        let task = f.conversation(owner.id).await?;
        let image = image(f, &task.id).await?;
        f.gateway.microvm_build(&image, MicrovmBuild::Begun);
        send(f, &cookie, &task.id, "while-it-is-built").await?;
        assert_eq!(
            waits_for(f, &cookie, &task.id).await?,
            Some(QueueReason::EnvironmentBuild)
        );
        assert_eq!(f.backend.creates_of(&task.id), 0, "no start was tried");
        assert_eq!(status(f, "while-it-is-built").await?, "queued");
        assert_eq!(
            f.backend.destroys.load(Ordering::SeqCst),
            0,
            "nobody's sandbox goes for a task that couldn't start yet"
        );
        f.gateway.microvm_build(&image, MicrovmBuild::Built);
        until_created(f, &task.id).await?;
        assert_eq!(f.backend.creates_of(&task.id), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-746
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_746_before_the_gateway_has_looked_what_to_build_a_microvm_task_waits_too(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &beside("slots=4\nper_user=4"), async |f| {
        let (owner, cookie) = f.admin().await?;
        let docker = f.conversation(owner.id).await?;
        choose(f, "firecracker").await?;
        let task = f.conversation(owner.id).await?;
        let look = f.gateway.microvm_look();
        send(f, &cookie, &task.id, "before-the-look").await?;
        assert_eq!(
            waits_for(f, &cookie, &task.id).await?,
            Some(QueueReason::EnvironmentBuild)
        );
        // A Docker task has nothing to wait for.
        send(f, &cookie, &docker.id, "in-docker").await?;
        until_created(f, &docker.id).await?;
        assert_eq!(f.backend.creates_of(&task.id), 0);
        // The look ends, however it ends: nothing to build, or nothing it could read.
        drop(look);
        until_created(f, &task.id).await
    })
    .await
}

// TEST: GW-I-746
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_746_a_restart_in_the_middle_keeps_the_waiting_message(pool: PgPool) -> TestResult {
    let config = alone("slots=4\nper_user=4");
    Box::pin(support::run_restarting_with(
        pool,
        None,
        &config,
        async |f| {
            let (owner, cookie) = f.admin().await?;
            choose(f, "firecracker").await?;
            let task = f.conversation(owner.id).await?;
            let image = image(f, &task.id).await?;
            f.gateway.microvm_build(&image, MicrovmBuild::Begun);
            send(f, &cookie, &task.id, "over-a-restart").await?;
            assert_eq!(
                waits_for(f, &cookie, &task.id).await?,
                Some(QueueReason::EnvironmentBuild)
            );
            f.restart().await?;
            until_created(f, &task.id).await?;
            assert_eq!(f.backend.creates_of(&task.id), 1);
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-756
/// The line serves before the gateway has ended its start: a message that waited over the restart isn't tried before it is
/// known what is built. The start is held up in its last step, by a lock on what that step writes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_756_nothing_is_tried_before_the_start_has_looked_what_to_build(
    pool: PgPool,
) -> TestResult {
    let config = alone("slots=4\nper_user=4");
    Box::pin(support::run_restarting_with(
        pool,
        None,
        &config,
        async |f| {
            let (owner, cookie) = f.admin().await?;
            choose(f, "firecracker").await?;
            let task = f.conversation(owner.id).await?;
            let image = image(f, &task.id).await?;
            f.gateway.microvm_build(&image, MicrovmBuild::Begun);
            send(f, &cookie, &task.id, "over-a-slow-start").await?;
            // A Take over that the restart cuts short: the start's last step hands it back, which writes it down.
            sqlx::query(
                "INSERT INTO screen_notices (id,conversation_id,kind,by_user,by_name,after_seq) \
                 VALUES (gen_random_uuid(),$1::uuid,'screen.taken_over',$2,'Somebody',0)",
            )
            .bind(task.id.as_str())
            .bind(owner.id)
            .execute(&f.pool)
            .await?;
            let options = f.pool.connect_options();
            let mut lock = sqlx::PgConnection::connect_with(&options).await?;
            sqlx::raw_sql("BEGIN; LOCK TABLE screen_notices IN SHARE MODE")
                .execute(&mut lock)
                .await?;
            let (backend, id) = (f.backend.clone(), task.id.clone());
            let held = tokio::spawn(async move {
                let held_up = "SELECT EXISTS(SELECT 1 FROM pg_locks WHERE NOT granted AND relation='screen_notices'::regclass)";
                while !sqlx::query_scalar::<_, bool>(held_up)
                    .fetch_one(&mut lock)
                    .await?
                {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                // The line looks at once and every second.
                tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                let tried = backend.creates_of(&id);
                sqlx::raw_sql("ROLLBACK").execute(&mut lock).await?;
                Ok::<_, sqlx::Error>(tried)
            });
            f.restart().await?;
            let tried = tokio::time::timeout(support::liveness(), held).await???;
            assert_eq!(tried, 0, "tried before the look");
            // Nothing is built here: the look's end lets it go.
            until_created(f, &task.id).await?;
            assert_eq!(f.backend.creates_of(&task.id), 1);
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-747
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_747_a_task_that_waits_for_a_build_holds_nobody_up_and_can_be_cancelled(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &beside("slots=1\nper_user=1"), async |f| {
        let (owner, cookie) = f.admin().await?;
        let docker = f.conversation(owner.id).await?;
        choose(f, "firecracker").await?;
        let task = f.conversation(owner.id).await?;
        let image = image(f, &task.id).await?;
        f.gateway.microvm_build(&image, MicrovmBuild::Begun);
        let sent = send(f, &cookie, &task.id, "waits").await?;
        // Behind it, with the host's and the person's only place: it goes at once.
        send(f, &cookie, &docker.id, "goes").await?;
        until_created(f, &docker.id).await?;
        assert_eq!(
            waits_for(f, &cookie, &task.id).await?,
            Some(QueueReason::EnvironmentBuild)
        );
        let path = format!("/api/v1/conversations/{}/messages/queued/{sent}", task.id);
        let taken_back = f
            .client
            .delete(f.url(&path))
            .header("origin", f.origin())
            .header("cookie", &cookie)
            .send()
            .await?;
        assert_eq!(taken_back.status(), 204);
        assert_eq!(status(f, "waits").await?, "cancelled");
        assert_eq!(waits_for(f, &cookie, &task.id).await?, None);
        f.gateway.microvm_build(&image, MicrovmBuild::Built);
        f.gateway.sandboxes().admission_pass_now().await?;
        assert_eq!(
            f.backend.creates_of(&task.id),
            0,
            "a cancelled message starts nothing"
        );
        Ok(())
    })
    .await
}

/// A task in `workspace`, made over the API.
async fn task_on(f: &Fixture, cookie: &str, workspace: &str, key: &str) -> Result<ConversationId> {
    let made = f
        .action(
            "/api/v1/conversations",
            cookie,
            Some(key),
            &json!({"title": key, "model_route": "local", "workspace_id": workspace}),
        )
        .await?;
    assert_eq!(made.status(), 201, "{key}");
    let body: Value = made.json().await?;
    Ok(body["id"].as_str().ok_or("id")?.parse()?)
}

// TEST: GW-I-747
/// A sandbox that lives over an upgrade answers its person, though an older message of another task in the workspace waits
/// for the build: neither its place is taken for that one, nor its own message held back.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_747_a_living_task_in_the_same_workspace_goes_on(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &alone("slots=4\nper_user=4"), async |f| {
        let (_, cookie) = f.admin().await?;
        choose(f, "firecracker").await?;
        let made = f
            .action(
                "/api/v1/workspaces",
                &cookie,
                None,
                &json!({"name": "Shared"}),
            )
            .await?;
        assert_eq!(made.status(), 201);
        let body: Value = made.json().await?;
        let workspace = body["id"].as_str().ok_or("workspace")?;
        let living = task_on(f, &cookie, workspace, "living").await?;
        let asleep = task_on(f, &cookie, workspace, "asleep").await?;
        let mut runtime = f.runtime_for(&living).await?;
        let image = image(f, &asleep).await?;
        f.gateway.microvm_build(&image, MicrovmBuild::Begun);
        send(f, &cookie, &asleep, "older").await?;
        assert_eq!(
            waits_for(f, &cookie, &asleep).await?,
            Some(QueueReason::EnvironmentBuild)
        );
        send(f, &cookie, &living, "newer").await?;
        // The gateway asks a microVM for the list of its files first, for the page's changes.
        let mut turn = runtime.try_action(support::liveness()).await?;
        while let Some(ClientFrame::WorkspaceRequest { request_id, op }) = &turn {
            link::answer(&mut runtime, *request_id, op, &BTreeMap::new()).await?;
            turn = runtime.try_action(support::liveness()).await?;
        }
        assert!(
            matches!(&turn, Some(ClientFrame::UserMessage { text, .. }) if text == "newer"),
            "{turn:?}"
        );
        assert_eq!(f.backend.creates_of(&asleep), 0);
        Ok(())
    })
    .await
}

/// What the environment of new tasks has as its present image, and what its check said.
async fn present(f: &Fixture, image: &str, check: (&str, Option<&str>)) -> TestResult {
    sqlx::query(
        "UPDATE templates SET image=$1,check_state=$2,check_reason=$3 WHERE name='minimal'",
    )
    .bind(image)
    .bind(check.0)
    .bind(check.1)
    .execute(&f.pool)
    .await?;
    Ok(())
}

// TEST: GW-I-755
/// An administrator saved an image that the check refuses. No task moves to it, so none waits for its file system; one
/// that may still be offered is waited for, as its check may come after the build.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_755_a_task_doesnt_wait_for_an_image_that_the_check_refused(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &alone("slots=4\nper_user=4"), async |f| {
        let (owner, cookie) = f.admin().await?;
        choose(f, "firecracker").await?;
        let task = f.conversation(owner.id).await?;
        let bound = image(f, &task.id).await?;
        let saved = format!("sha256:{}", "c".repeat(64));
        f.gateway.microvm_build(&saved, MicrovmBuild::Begun);
        present(f, &saved, ("unchecked", None)).await?;
        send(f, &cookie, &task.id, "goes-on-the-old-one").await?;
        for check in [("unchecked", None), ("refused", Some("rootfs_missing"))] {
            present(f, &saved, check).await?;
            assert_eq!(
                waits_for(f, &cookie, &task.id).await?,
                Some(QueueReason::EnvironmentBuild),
                "{check:?}"
            );
        }
        assert_eq!(f.backend.creates_of(&task.id), 0);
        present(f, &saved, ("refused", Some("entrypoint"))).await?;
        until_created(f, &task.id).await?;
        assert_eq!(image(f, &task.id).await?, bound, "it kept its image");
        // A new message to another such task, as it is accepted.
        let other = f.conversation(owner.id).await?;
        sqlx::query("UPDATE conversations SET template_digest=$2 WHERE id=$1::uuid")
            .bind(other.id.as_str())
            .bind(&bound)
            .execute(&f.pool)
            .await?;
        send(f, &cookie, &other.id, "at-once").await?;
        until_created(f, &other.id).await
    })
    .await
}

// TEST: GW-I-748
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_748_a_build_that_fails_ends_the_wait(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &alone("slots=4\nper_user=4"), async |f| {
        let (owner, cookie) = f.admin().await?;
        choose(f, "firecracker").await?;
        let task = f.conversation(owner.id).await?;
        let image = image(f, &task.id).await?;
        f.gateway.microvm_build(&image, MicrovmBuild::Begun);
        send(f, &cookie, &task.id, "its-build-fails").await?;
        assert_eq!(
            waits_for(f, &cookie, &task.id).await?,
            Some(QueueReason::EnvironmentBuild)
        );
        // The start is tried as before, and the engine says what is missing.
        f.backend.fail_create.store(true, Ordering::SeqCst);
        f.gateway.microvm_build(&image, MicrovmBuild::Failed);
        tokio::time::timeout(support::liveness(), async {
            while status(f, "its-build-fails").await? == "queued" {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await??;
        assert_eq!(waits_for(f, &cookie, &task.id).await?, None);
        Ok(())
    })
    .await
}

/// The engine's checks on an installation of microVMs alone: an environment is refused while its file system isn't
/// there, unless the gateway says that it is being built.
struct NeedsItsBuild {
    built: Mutex<bool>,
}

#[async_trait]
impl TemplateCheck for NeedsItsBuild {
    async fn check(&self, request: &CheckRequest<'_>) -> CheckOutcome {
        if !request.rootfs_under_way && !self.built.lock().is_ok_and(|built| *built) {
            return CheckOutcome::Refused(CheckReason::RootfsMissing);
        }
        CheckOutcome::Verified {
            warnings: SecretFiles::default(),
            base: request.name.to_owned(),
            image_id: request.image.to_owned(),
        }
    }
}

async fn until_checked(f: &Fixture, expected: &str) -> TestResult {
    let mut last = None;
    for _ in 0..500 {
        let (state, checked): (String, bool) = sqlx::query_as(
            "SELECT check_state, checked_version IS NOT DISTINCT FROM version FROM templates WHERE name='minimal'",
        )
        .fetch_one(&f.pool)
        .await?;
        if checked && state == expected {
            return Ok(());
        }
        last = Some((state, checked));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err(format!("never {expected}: {last:?}").into())
}

// TEST: GW-I-750
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_750_an_environment_stays_offered_while_it_is_built_and_is_checked_at_the_end(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &alone("slots=4\nper_user=4"), async |f| {
        let pinned: String = sqlx::query_scalar("SELECT image FROM templates WHERE name='minimal'")
            .fetch_one(&f.pool)
            .await?;
        let checks = Arc::new(NeedsItsBuild {
            built: Mutex::new(false),
        });
        f.gateway.microvm_build(&pinned, MicrovmBuild::Begun);
        f.gateway.start_template_checks(checks.clone());
        until_checked(f, "verified").await?;
        // It failed: now that is the environment's state, and nobody had to press Check again.
        f.gateway.microvm_build(&pinned, MicrovmBuild::Failed);
        until_checked(f, "refused").await?;
        // Built again, and well.
        f.gateway.microvm_build(&pinned, MicrovmBuild::Begun);
        *checks.built.lock().map_err(|_| "lock")? = true;
        f.gateway.microvm_build(&pinned, MicrovmBuild::Built);
        until_checked(f, "verified").await
    })
    .await
}

// TEST: GW-I-749
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_749_a_press_on_the_files_during_a_build_is_answered_at_once_and_starts_nothing(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &beside("slots=4\nper_user=4"), async |f| {
        let (owner, cookie) = f.admin().await?;
        choose(f, "firecracker").await?;
        let task = f.conversation(owner.id).await?;
        let image = image(f, &task.id).await?;
        f.gateway.microvm_build(&image, MicrovmBuild::Begun);
        let path = format!("/api/v1/conversations/{}/files", task.id);
        let refused = f.get(&path, &cookie).await?;
        assert_eq!(refused.status(), 409);
        let body: Value = refused.json().await?;
        assert_eq!(body["error"]["code"], "sandbox_not_ready", "{body}");
        assert_eq!(
            f.backend.creates_of(&task.id),
            0,
            "no start that can only fail"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-757
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_757_a_helper_whose_environment_is_built_says_so_to_its_person_and_its_lead(
    pool: PgPool,
) -> TestResult {
    let config = format!(
        "[agent_teams]\nenabled=true\n{}",
        alone("slots=4\nper_user=4")
    );
    support::run_configured(pool, None, &config, async |f| {
        let (owner, cookie) = f.admin().await?;
        choose(f, "firecracker").await?;
        let lead = f.conversation(owner.id).await?;
        let _runtime = f.runtime(&lead).await?;
        f.gateway
            .events()
            .append(&lead.id, support::started(1, "r-1")?)
            .await?;
        // The lead runs already; its environment's file system is made anew, and a helper needs that one.
        let image = image(f, &lead.id).await?;
        f.gateway.microvm_build(&image, MicrovmBuild::Begun);
        let token = f.backend.token(&lead.id).ok_or("lead runtime")?;
        let request = f
            .client
            .post(f.url("/runtime/teams/members"))
            .bearer_auth(token.expose_secret())
            .header("idempotency-key", "r-1:c-1")
            .header("x-tqa-run-id", "r-1")
            .json(
                &json!({"role": "editor", "workspace": "own_copy", "brief": {
                    "objective": "Check the draft.", "output": "Notes.", "boundaries": "Read only."
                }}),
            );
        let (status, body) = support::send_retrying(request).await?;
        assert_eq!(status, 201, "{body}");
        let id: ConversationId = body["member"]["conversation"]
            .as_str()
            .ok_or("id")?
            .parse()?;
        let path = format!("/api/v1/conversations/{}/team", lead.id);
        let helper = tokio::time::timeout(support::liveness(), async {
            loop {
                let team: Value = f.get(&path, &cookie).await?.json().await?;
                let helper = team["helpers"][0].clone();
                if helper["state"] == "queued" {
                    return Ok::<_, Box<dyn std::error::Error>>(helper);
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .map_err(|_| "the helper never stood in the line")??;
        assert_eq!(helper["reason"], "environment_build", "{helper}");
        assert!(helper["position"].is_null(), "nobody is ahead: {helper}");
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
        assert_eq!(transcript["now"]["reason"], "environment_build");
        // Both answers' description names it, so whoever reads the contract knows it.
        let contract = include_str!("../openapi.json");
        let reasons: Vec<&str> = contract
            .lines()
            .filter(|line| line.contains("While queued: "))
            .collect();
        assert_eq!(reasons.len(), 2, "{reasons:?}");
        for line in reasons {
            assert!(line.contains("environment_build"), "{line}");
        }
        assert_eq!(f.backend.creates_of(&id), 0, "no start was tried");
        f.gateway.microvm_build(&image, MicrovmBuild::Built);
        until_created(f, &id).await
    })
    .await
}
