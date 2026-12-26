//! SBX-D-010: the microVMs' own network beside Docker's sandboxes (ADR-0006's amendment of 29 Nov 2026), on the real
//! engine. The gateway makes it once, internal, from a free /24, attached at the subnet's second address; asking again
//! answers the same; the per-sandbox network sweep leaves it; a backend connecting again (a gateway restart) counts
//! its subnet as its own rather than refusing the pool as overlapped; and a Docker sandbox started beside it is not on
//! it.

use std::net::Ipv4Addr;

use tokio_util::sync::CancellationToken;
use tqa_sandbox::SandboxBackend;

#[path = "support/docker.rs"]
mod support;
use support::{TestResult, bounded, run};

#[tokio::test]
#[ignore = "needs Docker; run with --run-ignored all and TQA_DOCKER_TESTS=1"]
async fn sbx_d_010_the_microvm_network_is_made_once_kept_and_counted_as_its_own() -> TestResult {
    Box::pin(run(async |fixture| {
        let name = format!("{}-vm", fixture.prefix);
        let address = fixture.backend.ensure_vm_network(&name, None, &[]).await?;
        let network = bounded(fixture.docker.inspect_network(&name, None)).await?;
        assert_eq!(network.internal, Some(true));
        assert_eq!(network.driver.as_deref(), Some("bridge"));
        let labels = network.labels.clone().unwrap_or_default();
        assert_eq!(labels.get("tqa.instance"), Some(&fixture.prefix));
        // Never a per-sandbox network's subnet label, so the network sweep never takes it.
        assert!(!labels.contains_key("tqa.subnet"));
        let subnet = labels
            .get("tqa.vm_subnet")
            .ok_or("no microVM subnet label")?;
        let (network_address, prefix) = subnet.split_once('/').ok_or("subnet")?;
        let network_address: Ipv4Addr = network_address.parse()?;
        assert_eq!(prefix, "24");
        assert_eq!(network_address.octets()[..2], [10, 215]);
        assert_eq!(
            u32::from(address),
            u32::from(network_address) + 2,
            "the gateway takes the address after the bridge"
        );
        let gateway = bounded(
            fixture
                .docker
                .inspect_container(&format!("{}-gateway", fixture.prefix), None),
        )
        .await?;
        let attached = gateway
            .network_settings
            .and_then(|settings| settings.networks)
            .and_then(|networks| networks.get(&name).cloned())
            .and_then(|endpoint| endpoint.ip_address);
        assert_eq!(attached, Some(address.to_string()));

        // Asked again (every start asks), the same network and address.
        assert_eq!(
            fixture.backend.ensure_vm_network(&name, None, &[]).await?,
            address
        );
        // The per-sandbox network sweep leaves it.
        let sweep = fixture.backend.reconcile_networks(false).await?;
        assert_eq!((sweep.removed, sweep.failed), (0, 0), "{sweep:?}");
        assert!(
            bounded(fixture.docker.inspect_network(&name, None))
                .await
                .is_ok()
        );
        // A restarted gateway's backend counts the subnet as its own: its pool check doesn't refuse an overlap.
        let again = tqa_sandbox::docker::DockerBackend::connect(fixture.backend_config()?).await?;
        assert_eq!(again.ensure_vm_network(&name, None, &[]).await?, address);

        // A Docker sandbox beside it has its own network, never the microVMs'.
        let spec = fixture.spec("beside", false)?;
        let handle = fixture
            .backend
            .create(spec, CancellationToken::new())
            .await?;
        let sandbox = bounded(fixture.docker.inspect_container(&handle.id, None)).await?;
        let networks: Vec<String> = sandbox
            .network_settings
            .and_then(|settings| settings.networks)
            .map(|networks| networks.into_keys().collect())
            .unwrap_or_default();
        assert!(!networks.contains(&name), "{networks:?}");
        fixture.backend.destroy(&handle).await?;
        Ok(())
    }))
    .await
}

/// A microVM subnet an administrator chose inside the sandbox pool is this instance's own: a restarted gateway's pool
/// check doesn't refuse it as an overlap (without the label it would: the pool must overlap no other network).
#[tokio::test]
#[ignore = "needs Docker; run with --run-ignored all and TQA_DOCKER_TESTS=1"]
async fn sbx_d_010_a_microvm_subnet_inside_the_pool_is_this_instances_own() -> TestResult {
    run(async |fixture| {
        let pool = fixture.pool.cidr();
        // The pool's last /28, far from the lowest subnets sandboxes take first.
        let last = Ipv4Addr::from(u32::from(pool.network()) + 240);
        let subnet = tqa_sandbox::docker::Cidr::new(last, 28).ok_or("subnet")?;
        let name = format!("{}-vm", fixture.prefix);
        let address = fixture
            .backend
            .ensure_vm_network(&name, Some(subnet), &[])
            .await?;
        assert_eq!(u32::from(address), u32::from(last) + 2);
        let again = tqa_sandbox::docker::DockerBackend::connect(fixture.backend_config()?).await;
        assert!(
            again.is_ok(),
            "the restart refused its own microVM subnet: {again:?}",
            again = again.err()
        );
        Ok(())
    })
    .await
}

/// The microVMs' network never takes in a proxy that may say whose request it is (GW-I-472): a new one goes past it, one
/// that exists is refused, and so is a chosen subnet.
#[tokio::test]
#[ignore = "needs Docker; run with --run-ignored all and TQA_DOCKER_TESTS=1"]
async fn sbx_d_010_the_microvm_network_keeps_off_a_named_proxy() -> TestResult {
    run(async |fixture| {
        let one = |address: Ipv4Addr| tqa_sandbox::docker::Cidr::new(address, 32).ok_or("address");
        let all =
            tqa_sandbox::docker::Cidr::new(Ipv4Addr::new(10, 215, 0, 0), 16).ok_or("range")?;
        let name = format!("{}-vm", fixture.prefix);
        let none_left = fixture.backend.ensure_vm_network(&name, None, &[all]).await;
        assert!(
            matches!(none_left, Err(tqa_sandbox::SandboxError::Capacity)),
            "every candidate holds a proxy: {none_left:?}"
        );
        let address = fixture.backend.ensure_vm_network(&name, None, &[]).await?;
        let inside = one(Ipv4Addr::from(u32::from(address) + 3))?;
        let exists = fixture
            .backend
            .ensure_vm_network(&name, None, &[inside])
            .await;
        assert!(
            matches!(exists, Err(tqa_sandbox::SandboxError::Preflight(_))),
            "one that exists: {exists:?}"
        );
        Ok(())
    })
    .await
}

/// A same-named network another owner made is refused, never adopted.
#[tokio::test]
#[ignore = "needs Docker; run with --run-ignored all and TQA_DOCKER_TESTS=1"]
async fn sbx_d_010_a_network_another_owner_made_is_refused() -> TestResult {
    run(async |fixture| {
        let foreign = format!("{}-vm-foreign", fixture.prefix);
        bounded(
            fixture
                .docker
                .create_network(bollard::models::NetworkCreateRequest {
                    name: foreign.clone(),
                    internal: Some(true),
                    labels: Some(std::collections::HashMap::from([(
                        "tqa.instance".to_owned(),
                        fixture.prefix.clone(),
                    )])),
                    ..Default::default()
                }),
        )
        .await?;
        assert!(matches!(
            fixture.backend.ensure_vm_network(&foreign, None, &[]).await,
            Err(tqa_sandbox::SandboxError::Preflight(
                "the microVM network belongs to another owner"
            ))
        ));
        Ok(())
    })
    .await
}
