//! `[server]`: how people reach the gateway. `trusted_proxies` names the HTTPS proxies in front of it by address or range:
//! only what comes from one of them may say in `X-Forwarded-For` whose request it is (GW-I-472). None by default.
use crate::{GatewayError, egress::internal::Network};
use serde::Deserialize;

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;

/// Proxies or ranges of them at most.
const MAX_PROXIES: usize = 16;

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct ServerInput {
    trusted_proxies: Vec<String>,
}

/// The named proxies, checked against the networks agents run in: Docker's pool, and the microVMs' where one is set.
pub(super) fn named(
    input: &ServerInput,
    sandbox: &super::SandboxConfig,
    microvms: Option<&super::firecracker::FirecrackerSettings>,
) -> Result<Vec<Network>, GatewayError> {
    let sandboxes: Vec<_> = std::iter::once(sandbox.network_pool.cidr())
        .chain(microvms.and_then(|settings| settings.subnet))
        .filter_map(|network| Network::parse(&network.to_string()))
        .collect();
    trusted_proxies(input, &sandboxes)
}

/// The named proxies. `sandboxes` are the networks agents run in: a range that takes one in would let every command in a
/// sandbox choose whom it is counted as.
fn trusted_proxies(
    input: &ServerInput,
    sandboxes: &[Network],
) -> Result<Vec<Network>, GatewayError> {
    if input.trusted_proxies.len() > MAX_PROXIES {
        return Err(super::invalid(
            "server.trusted_proxies names at most 16 addresses or ranges",
        ));
    }
    input
        .trusted_proxies
        .iter()
        .map(|text| {
            let network = Network::parse(text.trim()).ok_or(super::invalid(
                "server.trusted_proxies: each entry is an address, such as 192.0.2.5, or a range, such as 192.0.2.0/24",
            ))?;
            if network.is_everything() {
                return Err(super::invalid(
                    "server.trusted_proxies: a range of all addresses would let anyone choose whom they are counted as",
                ));
            }
            if sandboxes.iter().any(|sandbox| network.meets(*sandbox)) {
                return Err(super::invalid(
                    "server.trusted_proxies takes in the sandboxes' own network: name the proxy's address alone",
                ));
            }
            Ok(network)
        })
        .collect()
}
