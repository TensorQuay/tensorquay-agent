//! SBX-U-026: the microVM network beside Docker's sandboxes (ADR-0006's amendment of 29 Nov 2026): its candidates,
//! the gateway's address on it, and which existing network counts as this instance's.
use std::{collections::HashMap, net::Ipv4Addr};

use bollard::models::{Ipam, IpamConfig, NetworkInspect};

use super::{VM_SUBNET_LABEL, apart, candidates, first_free, gateway_address, owned_subnet};
use crate::{SandboxError, docker::pool::Cidr};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// The candidate range's /24 number `third`, as Docker and the labels write it.
fn slash_24(third: u8) -> Result<Cidr, &'static str> {
    Cidr::new(Ipv4Addr::new(10, 215, third, 0), 24).ok_or("cidr")
}

fn network(instance: &str, label: Option<&str>, subnet: &str, internal: bool) -> NetworkInspect {
    let mut labels = HashMap::from([("tqa.instance".to_owned(), instance.to_owned())]);
    if let Some(label) = label {
        labels.insert(VM_SUBNET_LABEL.to_owned(), label.to_owned());
    }
    NetworkInspect {
        driver: Some("bridge".into()),
        internal: Some(internal),
        labels: Some(labels),
        ipam: Some(Ipam {
            config: Some(vec![IpamConfig {
                subnet: Some(subnet.into()),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn sbx_u_026_candidates_are_the_256_slash_24s_of_10_215() -> TestResult {
    let all: Vec<Cidr> = candidates().collect();
    assert_eq!(all.len(), 256);
    assert_eq!(all[0], slash_24(0)?);
    assert_eq!(all[255], slash_24(255)?);
    assert!(all.windows(2).all(|pair| !pair[0].overlaps(pair[1])));
    Ok(())
}

#[test]
fn sbx_u_026_the_gateway_takes_the_address_after_the_bridge() -> TestResult {
    let subnet = slash_24(7)?;
    assert_eq!(subnet.bridge(), Ipv4Addr::new(10, 215, 7, 1));
    assert_eq!(gateway_address(subnet)?, Ipv4Addr::new(10, 215, 7, 2));
    // A network too small to hold microVMs beside its bridge and the gateway is refused.
    let tiny = Cidr::new(Ipv4Addr::new(10, 215, 7, 0), 30).ok_or("cidr")?;
    assert!(matches!(
        gateway_address(tiny),
        Err(SandboxError::InvalidSpec {
            field: "network",
            ..
        })
    ));
    Ok(())
}

#[test]
fn sbx_u_026_only_this_instances_internal_microvm_network_is_used() -> TestResult {
    let (three, four) = (slash_24(3)?.to_string(), slash_24(4)?.to_string());
    let ours = network("tqa-sandboxes", Some(&three), &three, true);
    assert_eq!(owned_subnet(&ours, "tqa-sandboxes")?, slash_24(3)?);
    let foreign = |inspect: &NetworkInspect| {
        matches!(
            owned_subnet(inspect, "tqa-sandboxes"),
            Err(SandboxError::Preflight(
                "the microVM network belongs to another owner"
            ))
        )
    };
    // Another instance's, an unlabelled one, one whose label disagrees with its subnet, and one on the outside.
    assert!(foreign(&network("tqa-other", Some(&three), &three, true)));
    assert!(foreign(&network("tqa-sandboxes", None, &three, true)));
    assert!(foreign(&network(
        "tqa-sandboxes",
        Some(&four),
        &three,
        true
    )));
    assert!(foreign(&network(
        "tqa-sandboxes",
        Some(&three),
        &three,
        false
    )));
    Ok(())
}

// TEST: SBX-U-026
/// The proxies in front of the gateway stay outside (GW-I-472): a new network goes past the candidates that hold one, and
/// a network that exists with one inside is refused, by one address as by a range.
#[test]
fn sbx_u_026_a_proxy_s_address_stays_outside() -> TestResult {
    let inside = |third: u8| Cidr::new(Ipv4Addr::new(10, 215, third, 9), 32).ok_or("cidr");
    assert_eq!(first_free(&[]), Some(slash_24(0)?));
    assert_eq!(first_free(&[inside(0)?, inside(1)?]), Some(slash_24(2)?));
    let everything = Cidr::new(Ipv4Addr::new(10, 0, 0, 0), 8).ok_or("cidr")?;
    assert_eq!(first_free(&[everything]), None);
    for proxy in [inside(3)?, slash_24(3)?, everything] {
        assert!(
            matches!(apart(slash_24(3)?, &[proxy]), Err(SandboxError::Preflight(reason)) if reason.contains("trusted_proxies")),
            "{proxy}"
        );
    }
    assert!(apart(slash_24(3)?, &[inside(4)?]).is_ok());
    assert!(apart(slash_24(3)?, &[]).is_ok());
    Ok(())
}
