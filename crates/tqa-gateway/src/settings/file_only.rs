//! What only gateway.toml may set for a connector (ADR-0031 decision 7) or a decision engine (ADR-0013 point 6): a private
//! certificate authority, and plain `http`. The settings page shows such a record, says that these stay as they are and
//! sends everything else, so a save keeps them, and a start gives them back to a record that lost them (GW-I-699).
use std::path::PathBuf;

/// A record with the file-only settings.
pub(crate) trait FileOnly {
    fn address(&self) -> &str;
    fn settings(&self) -> (bool, Option<&PathBuf>);
    fn set(&mut self, insecure_http: bool, ca_file: Option<PathBuf>);
}

/// Gives `changed` the file-only settings of `from`: its authority always, plain `http` only for the address `from` has it
/// for. Whether that changed anything.
pub(crate) fn keep<T: FileOnly>(changed: &mut T, from: &T) -> bool {
    let (insecure_http, ca_file) = from.settings();
    let insecure_http = insecure_http && same_origin(changed.address(), from.address());
    if changed.settings() == (insecure_http, ca_file) {
        return false;
    }
    let ca_file = ca_file.cloned();
    changed.set(insecure_http, ca_file);
    true
}

fn same_origin(one: &str, other: &str) -> bool {
    matches!((url::Url::parse(one), url::Url::parse(other)), (Ok(one), Ok(other)) if one.origin() == other.origin())
}
