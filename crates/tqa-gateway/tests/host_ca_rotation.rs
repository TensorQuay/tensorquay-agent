//! GW-I-529 to GW-I-531 (ADR-0037 §6, amendment 10): after `rotate-host-ca` a run that goes on keeps its keyed
//! connections, for as long as its sandbox lives. A run trusts only the CA certificates it started with, so its sandbox
//! gets leaves of the CA it was made under: across the start that takes the new CA up, and every later one.
#[path = "support/keyed.rs"]
mod keyed;
#[path = "support/fixture.rs"]
mod support;

use keyed::*;
use sqlx::PgPool;
use std::path::PathBuf;
use support::{Fixture, TestResult};

fn place(f: &Fixture) -> PathBuf {
    f.config_storage_root().join("host-ca")
}

async fn rotate(f: &Fixture) -> TestResult {
    let now = time::OffsetDateTime::now_utc();
    tqa_gateway::rotate_host_ca(&place(f), now, false, support::liveness()).await?;
    Ok(())
}

/// The gateway starts again and the run's runtime dials it again, the run still going: the egress proxy's new address, and
/// the runtime (kept, so the run stays).
async fn started_again(
    f: &mut Fixture,
    hosts: &Hosts,
    run: &Run,
) -> Result<(std::net::SocketAddr, support::runtime::Runtime), Error> {
    f.restart().await?;
    f.gateway.trust_upstream_root(&hosts.ca)?;
    let runtime = f.runtime_for(&run.conversation.parse()?).await?;
    let (proxy, _task) = f.egress(hosts.resolver.clone()).await?;
    Ok((proxy, runtime))
}

/// A fresh keyed connection of the run, trusting only what the run started with.
async fn calls(run: &Run, proxy: std::net::SocketAddr) -> Result<String, Error> {
    let mut client = keyed_client(proxy, HOST, run.install.clone()).await?;
    let bearer = format!("Bearer {}", run.placeholder);
    Ok(echo(&mut client, get(HOST, "/echo", Some(&bearer))?)
        .await?
        .1)
}

// TEST: GW-I-529
/// A run's sandbox outlives the rotation by more than a lifetime (a long Take over, a pinned task): its keyed calls work
/// after the start that takes the new CA up and after a later one. The previous CA goes at the first start after the
/// sandbox has ended.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_529_a_run_keeps_its_keyed_connections_after_a_rotation(pool: PgPool) -> TestResult {
    let hosts = hosts().await?;
    Box::pin(support::run_restarting_with(
        pool,
        None,
        &config(5),
        async |f| {
            let run = keyed_run(f, &hosts).await?;
            assert!(calls(&run, run.proxy).await?.contains("you sent"));
            rotate(f).await?;
            let (proxy, _runtime) = started_again(f, &hosts, &run).await?;
            let first = calls(&run, proxy)
                .await
                .map_err(|error| format!("after the first start: {error}"))?;
            assert!(first.contains("you sent"));
            // The rotation is ten hours old, longer than a sandbox's lifetime.
            let long_ago = (time::OffsetDateTime::now_utc() - time::Duration::hours(10))
                .format(&time::format_description::well_known::Rfc3339)?;
            std::fs::write(place(f).join("host-ca-rotated"), long_ago)?;
            let (proxy, _runtime) = started_again(f, &hosts, &run).await?;
            let later = calls(&run, proxy)
                .await
                .map_err(|error| format!("after a later start: {error}"))?;
            assert!(later.contains("you sent"));
            assert!(place(f).join("host-ca-previous-key.pem").exists());
            // Its sandbox ends; the next start forgets the CA that only it needed.
            sqlx::query("DELETE FROM runtime_tokens")
                .execute(&f.pool)
                .await?;
            f.restart().await?;
            assert!(
                !place(f).join("host-ca-previous-key.pem").exists(),
                "kept for nobody"
            );
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-530
/// A sandbox made after the rotation and before the start that takes it up was made under the old CA: so are its leaves.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_530_a_sandbox_made_between_a_rotation_and_the_start_keeps_its_ca(
    pool: PgPool,
) -> TestResult {
    let hosts = hosts().await?;
    Box::pin(support::run_restarting_with(
        pool,
        None,
        &config(5),
        async |f| {
            rotate(f).await?;
            let run = keyed_run(f, &hosts).await?;
            assert!(calls(&run, run.proxy).await?.contains("you sent"));
            let (proxy, _runtime) = started_again(f, &hosts, &run).await?;
            let after = calls(&run, proxy)
                .await
                .map_err(|error| format!("after the start: {error}"))?;
            assert!(after.contains("you sent"));
            // A task's sandbox made from now on gets the new CA's, and trusts it.
            let owner = (run.owner.0, run.owner.1.as_str());
            let new = task_run(f, owner, proxy, KEYS[0].0).await?;
            let bearer = format!("Bearer {}", new.placeholder);
            let mut client = client_as(
                proxy,
                (&format!("{HOST}:443"), HOST),
                new.install.clone(),
                Some(&new.token),
            )
            .await?;
            assert!(
                echo(&mut client, get(HOST, "/echo", Some(&bearer))?)
                    .await?
                    .1
                    .contains("you sent")
            );
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-531
/// An installation that was rotated under an earlier release has no note of when the new CA began to issue: the first
/// start makes it, and the sandboxes there are keep their keyed connections.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_531_an_upgrade_after_a_rotation_keeps_the_running_sandboxes_ca(
    pool: PgPool,
) -> TestResult {
    let hosts = hosts().await?;
    Box::pin(support::run_restarting_with(
        pool,
        None,
        &config(5),
        async |f| {
            let run = keyed_run(f, &hosts).await?;
            rotate(f).await?;
            let _earlier = started_again(f, &hosts, &run).await?;
            let _ = std::fs::remove_file(place(f).join("host-ca-issuing"));
            let (proxy, _runtime) = started_again(f, &hosts, &run).await?;
            let after = calls(&run, proxy)
                .await
                .map_err(|error| format!("after the upgrade: {error}"))?;
            assert!(after.contains("you sent"));
            Ok(())
        },
    ))
    .await
}
