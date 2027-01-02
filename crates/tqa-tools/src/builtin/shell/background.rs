//! The environment of a command the runtime keeps running past its call, a watcher (ADR-0042): the shell's, without the
//! run's host keys, which go only to that run's processes (ADR-0037 §3).
use std::path::PathBuf;

/// What a watcher's environment is made of.
#[derive(Clone, Debug, Default)]
pub struct BackgroundEnvironment {
    /// Its home, the shell's: `<workspace>/.tqa/home`.
    pub home: PathBuf,
    /// The egress proxy, when the sandbox has one.
    pub proxy: Option<crate::ProxyEndpoint>,
    /// The CA bundle the proxy's certificates chain to, when there is one.
    pub ca_bundle: Option<PathBuf>,
    /// A Desktop's: the display and the session bus too.
    pub desktop: bool,
}

impl BackgroundEnvironment {
    /// Gives `command` this environment and nothing else.
    pub fn apply(&self, command: &mut tokio::process::Command) {
        command.env_clear();
        let desktop: &[&str] = if self.desktop {
            &super::DESKTOP_VARIABLES
        } else {
            &[]
        };
        for name in super::BASE_VARIABLES.iter().chain(desktop) {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command.env("HOME", &self.home);
        // A watcher's lines go through a pipe, where Python holds them back until 8 KiB are full: a plain print never
        // woke its task, and nobody was told (TOOL-U-198).
        command.env("PYTHONUNBUFFERED", "1");
        if let Some(bundle) = &self.ca_bundle {
            super::trust(command, bundle);
        }
        if let Some(proxy) = &self.proxy {
            super::proxy_variables(command, proxy);
        }
    }
}

#[cfg(test)]
#[path = "background_tests.rs"]
mod tests;
