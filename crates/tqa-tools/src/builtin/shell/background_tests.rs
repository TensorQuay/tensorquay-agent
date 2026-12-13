use super::BackgroundEnvironment;
use std::collections::BTreeMap;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// The environment `env` prints when run with `background`'s.
async fn seen(
    background: &BackgroundEnvironment,
) -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
    let mut command = tokio::process::Command::new("/usr/bin/env");
    background.apply(&mut command);
    let output = command.output().await?;
    Ok(String::from_utf8(output.stdout)?
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect())
}

// TEST: TOOL-U-166
/// A watcher gets the shell's environment: PATH, LANG, its home, the proxy with loopback left out of it, the CA bundle,
/// the display only on a Desktop, and nothing else of the runtime's, a run's host keys least of all (ADR-0042).
#[tokio::test]
async fn tool_u_166_a_watcher_gets_the_shell_s_environment_without_host_keys() -> TestResult {
    let plain = seen(&BackgroundEnvironment {
        home: "/workspace/.tqa/home".into(),
        ..BackgroundEnvironment::default()
    })
    .await?;
    assert_eq!(
        plain.get("HOME").map(String::as_str),
        Some("/workspace/.tqa/home")
    );
    assert_eq!(plain.get("PATH"), std::env::var("PATH").ok().as_ref());
    for name in plain.keys() {
        assert!(
            ["PATH", "LANG", "TERM", "HOME"].contains(&name.as_str()),
            "{name} is the runtime's, not a watcher's"
        );
    }
    let proxy = crate::ProxyEndpoint::new("http://proxy.example:3128")?;
    let full = seen(&BackgroundEnvironment {
        home: "/workspace/.tqa/home".into(),
        proxy: Some(proxy),
        ca_bundle: Some("/etc/tqa/ca.pem".into()),
        desktop: true,
    })
    .await?;
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        assert_eq!(
            full.get(name).map(String::as_str),
            Some("http://proxy.example:3128/"),
            "{name}"
        );
    }
    let bypass = full.get("NO_PROXY").ok_or("no NO_PROXY")?;
    assert!(
        bypass.contains("127.0.0.1") && bypass.contains("localhost"),
        "{bypass}"
    );
    assert_eq!(
        full.get("NODE_USE_ENV_PROXY").map(String::as_str),
        Some("1")
    );
    for name in crate::builtin::CA_BUNDLE_VARIABLES {
        assert_eq!(
            full.get(name).map(String::as_str),
            Some("/etc/tqa/ca.pem"),
            "{name}"
        );
    }
    assert!(
        !full.keys().any(|name| name.starts_with("TQA_")),
        "no runtime setting, no host key"
    );
    Ok(())
}
