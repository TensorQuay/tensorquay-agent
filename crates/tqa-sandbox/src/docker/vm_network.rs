//! The microVMs' own internal network beside Docker's sandboxes (ADR-0006's amendment of 29 Nov 2026). On one
//! network the two backends' sweeps would take each other's containers and per-sandbox folders, so microVMs run on a
//! network of their own, named apart from Docker's instance: the gateway makes it once, from a free /24 that no
//! network or route on the host overlaps, and attaches its own container at the subnet's second address, the one
//! address every microVM's rules allow.
//!
//! The network is labelled as this Docker instance's, so the pool check at the next start counts its subnet as its own
//! rather than a foreign overlap, but it never carries the per-sandbox subnet label, so the network sweep never
//! removes it.
use std::{collections::HashMap, net::Ipv4Addr};

use bollard::models::{
    EndpointIpamConfig, EndpointSettings, Ipam, IpamConfig, NetworkConnectRequest,
    NetworkCreateRequest,
};

use super::{DockerBackend, NetworkMode, io, pool::Cidr};
use crate::SandboxError;

/// The label holding the microVM network's subnet: read back by the pool check, never by the network sweep.
pub(super) const VM_SUBNET_LABEL: &str = "tqa.vm_subnet";
/// Where a microVM network's /24 is drawn from when none is configured: the range the microVM stacks use.
const CANDIDATES: (Ipv4Addr, u8) = (Ipv4Addr::new(10, 215, 0, 0), 16);
/// How many free candidates one creation tries when Docker refuses them as overlapping.
const MAX_ATTEMPTS: usize = 4;

impl DockerBackend {
    /// Makes sure the microVM network `name` exists and is this instance's, with the gateway container attached to it
    /// at the subnet's second address, and answers that address. `subnet` is the administrator's choice for a new
    /// network; without one, the first free /24 of the 10.215/16 range is used. It never takes in an address of
    /// `kept_free`, the proxies in front of the gateway, neither a new network nor one that exists (GW-I-472).
    ///
    /// # Errors
    /// `Preflight` without per-sandbox networks or a gateway container, for a network another owner made, one that takes in
    /// an address of `kept_free`, or a gateway attached at another address; `Capacity` when no candidate is free; transport errors.
    pub async fn ensure_vm_network(
        &self,
        name: &str,
        subnet: Option<Cidr>,
        kept_free: &[Cidr],
    ) -> Result<Ipv4Addr, SandboxError> {
        if self.config.network != NetworkMode::Internal {
            return Err(SandboxError::Preflight(
                "microVMs beside Docker sandboxes need per-sandbox networks",
            ));
        }
        let gateway = self
            .config
            .gateway_container
            .clone()
            .ok_or(SandboxError::Preflight(
                "microVMs beside Docker sandboxes need [sandbox] gateway_container",
            ))?;
        if name == self.config.network_prefix {
            return Err(SandboxError::invalid(
                "network",
                "the microVM network must differ from the Docker sandboxes' network",
            ));
        }
        let subnet = match io::request(
            self.config.operation_timeout,
            self.docker.inspect_network(name, None),
        )
        .await
        {
            Ok(network) => {
                let existing = owned_subnet(&network, &self.config.network_prefix)?;
                // A subnet set after the network was made is not silently ignored.
                if subnet.is_some_and(|wanted| wanted != existing) {
                    return Err(SandboxError::Preflight(
                        "the microVM network exists with another subnet than [firecracker] subnet",
                    ));
                }
                existing
            }
            Err(SandboxError::NotFound) => self.create_vm_network(name, subnet, kept_free).await?,
            Err(error) => return Err(error),
        };
        apart(subnet, kept_free)?;
        let address = gateway_address(subnet)?;
        self.attach_at(name, &gateway, address).await?;
        Ok(address)
    }

    async fn create_vm_network(
        &self,
        name: &str,
        wanted: Option<Cidr>,
        kept_free: &[Cidr],
    ) -> Result<Cidr, SandboxError> {
        let mut refused = kept_free.to_vec();
        for _ in 0..MAX_ATTEMPTS {
            let subnet = match wanted {
                Some(subnet) => {
                    apart(subnet, kept_free)?;
                    subnet
                }
                None => self.free_subnet(&refused).await?,
            };
            let created = tokio::time::timeout(
                self.config.create_timeout,
                self.docker
                    .create_network(self.vm_network_request(name, subnet)),
            )
            .await
            .map_err(|_| SandboxError::Timeout)?;
            match created {
                Ok(_) => {
                    tracing::info!(subnet = %subnet, "created the microVM network");
                    return Ok(subnet);
                }
                // Another network took the subnet since the listing: the next free one is tried.
                Err(error) if wanted.is_none() && super::sandbox_network::overlapping(&error) => {
                    refused.push(subnet);
                }
                Err(error) => return Err(io::map_error(&error)),
            }
        }
        Err(SandboxError::Capacity)
    }

    /// The first /24 of the candidates that no engine network, route or the sandbox pool overlaps.
    async fn free_subnet(&self, refused: &[Cidr]) -> Result<Cidr, SandboxError> {
        let networks = io::request(
            self.config.operation_timeout,
            self.docker
                .list_networks(None::<bollard::query_parameters::ListNetworksOptions>),
        )
        .await?;
        let routes = tokio::fs::read_to_string("/proc/net/route")
            .await
            .map(|text| super::pool::routes(&text))
            .unwrap_or_default();
        let taken: Vec<Cidr> = networks
            .iter()
            .filter_map(|network| network.ipam.as_ref()?.config.as_ref())
            .flatten()
            .filter_map(|config| config.subnet.as_deref().and_then(Cidr::parse))
            .chain(routes.iter().filter_map(|route| Cidr::parse(route)))
            .chain([self.config.network_pool.cidr()])
            .chain(refused.iter().copied())
            .collect();
        first_free(&taken).ok_or(SandboxError::Capacity)
    }

    fn vm_network_request(&self, name: &str, subnet: Cidr) -> NetworkCreateRequest {
        NetworkCreateRequest {
            name: name.into(),
            driver: Some("bridge".into()),
            internal: Some(true),
            enable_ipv6: Some(false),
            ipam: Some(Ipam {
                config: Some(vec![IpamConfig {
                    subnet: Some(subnet.to_string()),
                    gateway: Some(subnet.bridge().to_string()),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            labels: Some(HashMap::from([
                ("tqa.instance".into(), self.config.network_prefix.clone()),
                (VM_SUBNET_LABEL.into(), subnet.to_string()),
            ])),
            ..Default::default()
        }
    }

    /// Attaches `gateway` to `name` at `address`; already there is success, anywhere else on it is refused.
    async fn attach_at(
        &self,
        name: &str,
        gateway: &str,
        address: Ipv4Addr,
    ) -> Result<(), SandboxError> {
        let inspected = io::request(
            self.config.operation_timeout,
            self.docker.inspect_container(gateway, None),
        )
        .await
        .map_err(|error| match error {
            SandboxError::NotFound => {
                SandboxError::Preflight("the configured gateway container does not exist")
            }
            other => other,
        })?;
        let attached = inspected
            .network_settings
            .as_ref()
            .and_then(|settings| settings.networks.as_ref())
            .and_then(|networks| networks.get(name));
        if let Some(endpoint) = attached {
            return if endpoint.ip_address.as_deref() == Some(address.to_string().as_str()) {
                Ok(())
            } else {
                Err(SandboxError::Preflight(
                    "the gateway is on the microVM network at another address",
                ))
            };
        }
        io::request(
            self.config.create_timeout,
            self.docker.connect_network(
                name,
                NetworkConnectRequest {
                    container: gateway.into(),
                    endpoint_config: Some(EndpointSettings {
                        ipam_config: Some(EndpointIpamConfig {
                            ipv4_address: Some(address.to_string()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                },
            ),
        )
        .await?;
        tracing::info!("attached the gateway to the microVM network");
        Ok(())
    }
}

/// The /24 candidates for a new microVM network, in order.
fn candidates() -> impl Iterator<Item = Cidr> {
    let (base, prefix) = CANDIDATES;
    let count = 1_u32 << (24 - prefix);
    (0..count)
        .filter_map(move |index| Cidr::new(Ipv4Addr::from(u32::from(base) + (index << 8)), 24))
}

/// The first candidate that none of `taken` overlaps.
fn first_free(taken: &[Cidr]) -> Option<Cidr> {
    candidates().find(|candidate| !taken.iter().any(|other| other.overlaps(*candidate)))
}

/// Refuses a microVM network that takes in an address of `kept_free`.
fn apart(subnet: Cidr, kept_free: &[Cidr]) -> Result<(), SandboxError> {
    if kept_free.iter().any(|free| free.overlaps(subnet)) {
        return Err(SandboxError::Preflight(
            "the microVM network takes in an address of [server] trusted_proxies: name the proxy's address alone, or choose \
             another [firecracker] subnet",
        ));
    }
    Ok(())
}

/// The gateway's address on a microVM network: the subnet's second, after the bridge.
fn gateway_address(subnet: Cidr) -> Result<Ipv4Addr, SandboxError> {
    if subnet.prefix() > 29 {
        return Err(SandboxError::invalid(
            "network",
            "the microVM network needs room for its microVMs",
        ));
    }
    Ok(Ipv4Addr::from(u32::from(subnet.network()) + 2))
}

/// An existing microVM network's subnet, when it is this instance's internal bridge with the subnet it was made with.
fn owned_subnet(
    network: &bollard::models::NetworkInspect,
    instance: &str,
) -> Result<Cidr, SandboxError> {
    let foreign = || SandboxError::Preflight("the microVM network belongs to another owner");
    let labels = network.labels.as_ref().ok_or_else(foreign)?;
    let labelled = labels
        .get(VM_SUBNET_LABEL)
        .and_then(|text| Cidr::parse(text))
        .ok_or_else(foreign)?;
    let configured = network
        .ipam
        .as_ref()
        .and_then(|ipam| ipam.config.as_ref())
        .into_iter()
        .flatten()
        .filter_map(|config| config.subnet.as_deref().and_then(Cidr::parse))
        .any(|subnet| subnet == labelled);
    if labels.get("tqa.instance").map(String::as_str) != Some(instance)
        || network.driver.as_deref() != Some("bridge")
        || network.internal != Some(true)
        || !configured
    {
        return Err(foreign());
    }
    Ok(labelled)
}

#[cfg(test)]
#[path = "vm_network_tests.rs"]
mod tests;
