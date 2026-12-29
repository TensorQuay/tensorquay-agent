//! GW-I-326, GW-I-327, GW-I-328 and E2E-OPS-001: the administrator's Sandboxes page on a real Docker engine with the testkit's fake model.
//! Each runs `deploy/tests/sandboxes_stack.py` against an owned stack (its own name, pool, port and installation).
//! And E2E-OPS-002 to E2E-OPS-005: what an administrator does to an installation by the guides, in
//! `deploy/tests/installation_stack.py`, on stacks of the same kind.
//! E2E-NET-002: a server of the person's own network, in `deploy/tests/internet_stack.py`; that script's other cases need
//! the internet or many minutes and run by hand before a release.
use std::{error::Error, process::Stdio, time::Duration};

async fn contract(case: &str) -> Result<(), Box<dyn Error>> {
    run("deploy/tests/sandboxes_stack.py", case).await
}

async fn installation(case: &str) -> Result<(), Box<dyn Error>> {
    run("deploy/tests/installation_stack.py", case).await
}

async fn run(script: &str, case: &str) -> Result<(), Box<dyn Error>> {
    if std::env::var("TQA_DOCKER_TESTS").ok().as_deref() != Some("1") {
        return Err("Docker tests require TQA_DOCKER_TESTS=1".into());
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or("workspace root")?;
    let status = tokio::time::timeout(
        Duration::from_mins(15),
        tokio::process::Command::new("python3")
            .args([script, case])
            .env("PYTHONPATH", "deploy/tests")
            .current_dir(root)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await??;
    assert!(
        status.success(),
        "real-stack contract failed: {script} {case}"
    );
    Ok(())
}

// TEST: GW-I-326
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn gw_i_326_the_listing_names_three_sandboxes_of_two_people_and_measures_them_on_the_real_engine()
-> Result<(), Box<dyn Error>> {
    contract("listing").await
}

// TEST: GW-I-327
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn gw_i_327_an_administrators_stop_on_the_real_engine_and_the_task_resumes_on_its_files()
-> Result<(), Box<dyn Error>> {
    contract("stop").await
}

// TEST: GW-I-328
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn gw_i_328_the_leak_verdict_on_the_real_engine_sweeps_counts_and_names_what_survives()
-> Result<(), Box<dyn Error>> {
    contract("verdict").await
}

// TEST: E2E-OPS-001
/// The page itself in a browser, which this case drives through `deploy/tests/sandboxes_page.mjs`.
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1, built gateway, runtime, web and model images, and the web's Playwright browser"]
async fn e2e_ops_001_the_sandboxes_page_and_the_leak_verdict_as_an_administrator_reads_them()
-> Result<(), Box<dyn Error>> {
    contract("page").await
}

// TEST: E2E-OPS-002
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn e2e_ops_002_a_password_set_from_the_host_by_the_guides_own_lines()
-> Result<(), Box<dyn Error>> {
    installation("password").await
}

// TEST: E2E-OPS-003
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn e2e_ops_003_behind_a_real_https_proxy_each_computer_has_its_own_tries()
-> Result<(), Box<dyn Error>> {
    installation("proxy").await
}

// TEST: E2E-OPS-004
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn e2e_ops_004_a_task_uses_the_installations_skill_and_keeps_it() -> Result<(), Box<dyn Error>>
{
    installation("skills").await
}

// TEST: E2E-OPS-005
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn e2e_ops_005_a_full_storage_disk_loses_nothing_and_all_goes_on_with_room()
-> Result<(), Box<dyn Error>> {
    installation("disk").await
}

// TEST: E2E-NET-002
#[tokio::test]
#[ignore = "requires TQA_DOCKER_TESTS=1 and built gateway, runtime, web and model images"]
async fn e2e_net_002_a_server_of_the_own_network_is_reached_by_its_name()
-> Result<(), Box<dyn Error>> {
    run("deploy/tests/internet_stack.py", "internal").await
}
