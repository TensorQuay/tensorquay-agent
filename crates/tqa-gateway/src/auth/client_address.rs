//! Whose request it is, for the limits that count by address (SEC-009, GW-I-472): the connection's address, unless that is
//! a proxy the administrator named (`[server] trusted_proxies`). A proxy adds the address it was reached from at the right
//! end of `X-Forwarded-For`; what stands to the left of that, its sender wrote. So the header is read from the right, and
//! the first address that isn't itself such a proxy is the person's. From any other connection it is never read: a header
//! anyone can write must not choose who is counted. A sandbox is never known by this, only by its connection.
use crate::{GatewayError, app::State, egress::internal::Network};
use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{HeaderMap, request::Parts},
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
};

#[cfg(test)]
#[path = "client_address_tests.rs"]
mod tests;

const FORWARDED_FOR: &str = "x-forwarded-for";
/// Proxies one behind the other that are looked through at most.
const MAX_HOPS: usize = 8;
/// Addresses the log names as ones that forward requests at most: anyone can add one.
const MAX_TOLD: usize = 8;

/// The address a request is counted by.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClientAddress(pub IpAddr);

impl FromRequestParts<Arc<State>> for ClientAddress {
    type Rejection = GatewayError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<State>,
    ) -> Result<Self, Self::Rejection> {
        Self::of(parts, state)
    }
}

impl ClientAddress {
    /// The address `parts` are counted by.
    ///
    /// # Errors
    /// `401` for a request without a connection's address, which no listener makes.
    pub(crate) fn of(parts: &Parts, state: &State) -> Result<Self, GatewayError> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip())
            .ok_or(GatewayError::Unauthorized)?;
        let trusted = &state.config.trusted_proxies;
        state.forwarders.tell(trusted, peer, &parts.headers);
        Ok(Self(client(trusted, peer, &parts.headers)))
    }
}

fn named(trusted: &[Network], address: IpAddr) -> bool {
    trusted.iter().any(|proxy| proxy.contains(address))
}

/// The person's address behind the `trusted` proxies, or the connection's own where that can't be told.
fn client(trusted: &[Network], peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    if !named(trusted, peer) {
        return peer;
    }
    // Several header lines are one list, in their order.
    let entries = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .rev()
        .flat_map(|line| line.to_str().unwrap_or_default().rsplit(','));
    for entry in entries.take(MAX_HOPS) {
        match address(entry) {
            Some(address) if named(trusted, address) => {}
            Some(address) => return address,
            // What a named proxy wrote can't be read: nothing to its left can be believed.
            None => return peer,
        }
    }
    peer
}

/// One entry: an address, or one with a port, as some proxies write it.
fn address(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    let address = entry
        .parse::<IpAddr>()
        .or_else(|_| entry.parse::<SocketAddr>().map(|socket| socket.ip()))
        .or_else(|_| {
            entry
                .strip_prefix('[')
                .and_then(|entry| entry.strip_suffix(']'))
                .unwrap_or_default()
                .parse()
        })
        .ok()?;
    // An IPv4 address written as IPv6 is that IPv4 address: else one person had two.
    Some(match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
        IpAddr::V4(_) => address,
    })
}

/// The addresses the log has named as ones that forward requests ([`Forwarders::first_seen`]).
#[derive(Default)]
pub(crate) struct Forwarders(Mutex<Vec<IpAddr>>);

impl Forwarders {
    /// Tells the log which address a proxy reaches the gateway from: an administrator can't see it otherwise, least of all
    /// behind the engine's own address translation. The header is anyone's to write, so the line trusts nothing and says
    /// to name only an address one knows; and it comes once for each address, so nobody uses it up for the proxy.
    fn tell(&self, trusted: &[Network], peer: IpAddr, headers: &HeaderMap) {
        if self.first_seen(trusted, peer, headers) {
            tracing::warn!(address = %peer,
                "requests from this address say that they come from someone else, as a proxy's do, and share one limit for sign-ins and API tokens; if you know the address as your HTTPS proxy's, name it in [server] trusted_proxies; if you don't know it, don't: anyone can write such a header");
        }
    }

    /// Whether this is the first forwarded request from an address that isn't a named proxy; for [`MAX_TOLD`] addresses.
    fn first_seen(&self, trusted: &[Network], peer: IpAddr, headers: &HeaderMap) -> bool {
        if !headers.contains_key(FORWARDED_FOR) || named(trusted, peer) {
            return false;
        }
        let mut told = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let first = told.len() < MAX_TOLD && !told.contains(&peer);
        if first {
            told.push(peer);
        }
        first
    }
}
