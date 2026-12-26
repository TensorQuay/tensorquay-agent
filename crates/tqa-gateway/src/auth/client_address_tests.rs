//! GW-U-263: the address a request is counted by.
use super::{Forwarders, client};
use crate::egress::internal::Network;
use axum::http::{HeaderMap, HeaderValue};
use std::net::IpAddr;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const PROXY: &str = "192.0.2.5";

/// Who is counted for a connection from `peer` with these header lines, the proxies 192.0.2.5, 192.0.2.128/25 and
/// `2001:db8:1::/64` named.
fn counted(peer: &str, lines: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let trusted = ["192.0.2.5", "192.0.2.128/25", "2001:db8:1::/64"]
        .iter()
        .map(|text| Network::parse(text).ok_or("network"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut headers = HeaderMap::new();
    for line in lines {
        headers.append("x-forwarded-for", HeaderValue::from_str(line)?);
    }
    Ok(client(&trusted, peer.parse::<IpAddr>()?, &headers).to_string())
}

// TEST: GW-U-263
#[test]
fn gw_u_263_the_rightmost_address_that_is_no_proxy_is_the_persons() -> TestResult {
    for (lines, person) in [
        (&["203.0.113.7"][..], "203.0.113.7"),
        // Written by the person themselves, left of what the proxy added.
        (&["198.51.100.1, 203.0.113.7"], "203.0.113.7"),
        (&["198.51.100.1", "203.0.113.7"], "203.0.113.7"),
        (&["nonsense, 203.0.113.7"], "203.0.113.7"),
        // The second line is a named proxy's alone: the first one's last address is the person's.
        (&["198.51.100.1, 203.0.113.7", "192.0.2.139"], "203.0.113.7"),
        // Two and three proxies in a row, all named.
        (&["203.0.113.7, 192.0.2.139"], "203.0.113.7"),
        (&["203.0.113.7, 2001:db8:1::1, 192.0.2.139"], "203.0.113.7"),
        // One in between isn't named: it is as far as anyone can be believed.
        (&["203.0.113.7, 192.0.2.1, 192.0.2.139"], "192.0.2.1"),
        (&["  203.0.113.7  "], "203.0.113.7"),
        (&["203.0.113.7:51234"], "203.0.113.7"),
        (&["2001:db8::7"], "2001:db8::7"),
        (&["[2001:db8::7]"], "2001:db8::7"),
        (&["[2001:db8::7]:51234"], "2001:db8::7"),
        (&["::ffff:203.0.113.7"], "203.0.113.7"),
    ] {
        assert_eq!(counted(PROXY, lines)?, person, "{lines:?}");
    }
    Ok(())
}

// TEST: GW-U-263
#[test]
fn gw_u_263_what_cant_be_read_counts_as_the_proxy() -> TestResult {
    let two_hundred = vec!["192.0.2.139"; 200].join(", ");
    for lines in [
        &[][..],
        &[""],
        &[", ,"],
        &["unknown"],
        &["203.0.113.7, "],
        &["203.0.113.7, _hidden"],
        &["203.0.113.999"],
        &["192.0.2.139, 192.0.2.138"],
        // Bounded: nobody has that many proxies.
        &[two_hundred.as_str()],
        &["203.0.113.7", two_hundred.as_str()],
    ] {
        assert_eq!(counted(PROXY, lines)?, PROXY, "{lines:?}");
    }
    let mut headers = HeaderMap::new();
    headers.append(
        "x-forwarded-for",
        HeaderValue::from_bytes(b"203.0.113.7\xff")?,
    );
    let trusted = [Network::parse(PROXY).ok_or("network")?];
    assert_eq!(
        client(&trusted, PROXY.parse()?, &headers),
        PROXY.parse::<IpAddr>()?
    );
    Ok(())
}

// TEST: GW-U-263
#[test]
fn gw_u_263_from_any_other_connection_the_header_is_never_read() -> TestResult {
    for peer in ["192.0.2.6", "192.0.2.1", "192.0.2.99", "2001:db8::5"] {
        assert_eq!(counted(peer, &["203.0.113.7"])?, peer);
    }
    let mut headers = HeaderMap::new();
    headers.append("x-forwarded-for", HeaderValue::from_static("203.0.113.7"));
    let peer: IpAddr = PROXY.parse()?;
    assert_eq!(client(&[], peer, &headers), peer, "no proxy is named");
    Ok(())
}

// TEST: GW-U-263
/// The log names each address that forwards requests once, so a desk that writes the header first doesn't take the proxy's
/// line; eight at most; never a named proxy, nor a request without the header.
#[test]
fn gw_u_263_the_log_names_each_forwarding_address_once() -> TestResult {
    let trusted = [Network::parse(PROXY).ok_or("network")?];
    let told = Forwarders::default();
    let mut forwarded = HeaderMap::new();
    forwarded.append("x-forwarded-for", HeaderValue::from_static("203.0.113.7"));
    let desk: IpAddr = "192.0.2.50".parse()?;
    let first = |peer: IpAddr| told.first_seen(&trusted, peer, &forwarded);
    assert!(
        !told.first_seen(&trusted, desk, &HeaderMap::new()),
        "no header"
    );
    assert!(!first(PROXY.parse()?), "it is named already");
    assert!(first(desk), "a desk that writes the header itself");
    assert!(first("192.0.2.1".parse()?), "the proxy, after the desk");
    assert!(!first(desk) && !first("192.0.2.1".parse()?), "each once");
    let more = (60..80)
        .filter(|last| first(IpAddr::from([192, 0, 2, *last])))
        .count();
    assert_eq!(more, 6, "eight in all");
    Ok(())
}
