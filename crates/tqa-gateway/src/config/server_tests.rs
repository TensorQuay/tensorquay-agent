//! GW-U-263: `[server] trusted_proxies`.
use crate::GatewayConfig;
use std::error::Error;

fn config(extra: &str) -> String {
    let image = format!("sha256:{}", "a".repeat(64));
    format!(
        "listen='127.0.0.1:8080'\npublic_origin='http://localhost:8080'\nmodels_path='/etc/tqa/models.toml'\n\
         [storage]\nroot='/srv/tqa'\n[runtime]\nbackend='docker'\nimage='{image}'\n{extra}"
    )
}

// TEST: GW-U-263
#[test]
fn gw_u_263_no_proxy_is_trusted_by_default() -> Result<(), Box<dyn Error>> {
    assert!(
        GatewayConfig::from_toml(&config(""))?
            .trusted_proxies
            .is_empty()
    );
    assert!(
        GatewayConfig::from_toml(&config("[server]\n"))?
            .trusted_proxies
            .is_empty()
    );
    let named = GatewayConfig::from_toml(&config(
        "[server]\ntrusted_proxies=['192.0.2.5', '198.51.100.0/24', '2001:db8::5']\n",
    ))?;
    assert_eq!(named.trusted_proxies.len(), 3);
    Ok(())
}

// TEST: GW-U-263
#[test]
fn gw_u_263_a_wrong_entry_stops_the_start_and_is_named() {
    let many = format!("[{}]", vec!["'192.0.2.1'"; 17].join(","));
    let pool = tqa_sandbox::docker::SubnetPool::default()
        .cidr()
        .to_string();
    let whole = format!("['{pool}']");
    let one = format!("['{}']", pool.split('/').next().unwrap_or_default());
    for (list, said) in [
        ("['proxy.example']", "each entry is an address"),
        ("['']", "each entry is an address"),
        ("['192.0.2.0/33']", "each entry is an address"),
        ("['192.0.2.1/']", "each entry is an address"),
        ("['0.0.0.0/0']", "a range of all addresses"),
        ("['::/0']", "a range of all addresses"),
        // An address of the pool, the whole pool, and a range that takes it in.
        (one.as_str(), "the sandboxes' own network"),
        (whole.as_str(), "the sandboxes' own network"),
        ("['0.0.0.0/1']", "the sandboxes' own network"),
        (many.as_str(), "at most 16"),
    ] {
        let refused =
            GatewayConfig::from_toml(&config(&format!("[server]\ntrusted_proxies={list}\n")))
                .map_or_else(|error| error.to_string(), |_| "accepted".into());
        assert!(
            refused.contains("server.trusted_proxies") && refused.contains(said),
            "{list}: {refused}"
        );
    }
}
