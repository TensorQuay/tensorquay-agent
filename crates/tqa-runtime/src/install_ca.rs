//! The install CA: the proxy answers for a host that a run holds a key for with this authority's certificate, whatever
//! program asks (ADR-0037 §6). Here is what each kind of program in the sandbox needs to trust it.
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use tqa_tools::builtin::WGET_SETTINGS_FILE;

use crate::{IoCause, RuntimeError};

/// The image's own CA roots, which the install CA joins.
const SYSTEM_BUNDLE: &str = "/etc/ssl/certs/ca-certificates.crt";
/// The image's own settings of wget, which name no bundle.
const SYSTEM_WGET_SETTINGS: &str = "/etc/wgetrc";
/// The browsers' policy. The image's `/etc/chromium/policies/managed/tqa-install-ca.json` is a link to it in the state
/// directory (images/runtime/Dockerfile): Chromium knows no variable for a bundle, and reads its policies as it starts.
const BROWSER_POLICY_FILE: &str = "browser-policy.json";

/// Writes what the programs read to `state`: the bundle, the image's roots and then the install CA, whose path it returns;
/// wget's settings, which name it; and the browsers' policy. No bundle without an install CA, or when the image has no
/// roots to extend: a bundle of the install CA alone would break every other site, while without it only keyed hosts
/// fail, with a certificate error.
///
/// # Errors
/// Host I/O failures of the bundle. Without the other two only wget or the browsers refuse a keyed host, so a failure
/// there is logged and the run goes on.
pub(crate) fn trusted(
    state: &Path,
    host_ca: Option<&str>,
) -> Result<Option<PathBuf>, RuntimeError> {
    let policy = state.join(BROWSER_POLICY_FILE);
    let Some(host_ca) = host_ca else {
        // One of an earlier session: this installation has no such authority any more.
        logged("browser policy removal", removed(&policy));
        return Ok(None);
    };
    logged(
        "browser policy write",
        replaced(&policy, &browser_policy(host_ca)),
    );
    let Ok(system) = std::fs::read_to_string(SYSTEM_BUNDLE) else {
        tracing::warn!("the image has no CA roots; keyed hosts' certificates won't be trusted");
        return Ok(None);
    };
    let path = state.join("host-ca-bundle.pem");
    let separator = if system.ends_with('\n') { "" } else { "\n" };
    // Named only once it is whole: running programs read it again, and one cut short would fail every https address.
    replaced(&path, &format!("{system}{separator}{host_ca}"))
        .map_err(|error| RuntimeError::Io(IoCause::of("host CA bundle write", &error)))?;
    let settings = std::fs::read_to_string(SYSTEM_WGET_SETTINGS).unwrap_or_default();
    let settings = format!("{settings}\nca_certificate = {}\n", path.display());
    logged(
        "wget settings write",
        replaced(&path.with_file_name(WGET_SETTINGS_FILE), &settings),
    );
    Ok(Some(path))
}

/// [`trusted`] on a blocking thread, for at most `limit` and until `stop`: a state folder that answers nothing, as on a
/// volume that hangs, holds up neither a run's start nor the supervisor (RT-I-131).
///
/// # Errors
/// As [`trusted`]; `Timeout` past the limit, `Stopped` at a stop.
pub(crate) async fn written(
    time: &crate::time::Time,
    (limit, stop): (std::time::Duration, &tokio_util::sync::CancellationToken),
    state: PathBuf,
    host_ca: Option<String>,
) -> Result<Option<PathBuf>, RuntimeError> {
    let writing = tokio::task::spawn_blocking(move || trusted(&state, host_ca.as_deref()));
    time.wait(limit, stop, writing)
        .await?
        .map_err(|_| RuntimeError::Worker)?
}

/// The policy that has Chromium trust each certificate of `pem`, beside the authorities it ships with.
fn browser_policy(pem: &str) -> String {
    let mut certificates: Vec<String> = Vec::new();
    for line in pem.lines().map(str::trim) {
        if line.starts_with("-----BEGIN") {
            certificates.push(String::new());
        } else if !line.starts_with("-----")
            && let Some(certificate) = certificates.last_mut()
        {
            certificate.push_str(line);
        }
    }
    serde_json::json!({ "CACertificates": certificates }).to_string()
}

/// One writer at a time: a run that starts and a browser that is started again can come in one instant, and share the name
/// aside (RT-I-131).
static WRITER: Mutex<()> = Mutex::new(());

/// Writes `content` aside and names it, so that a browser that starts just now never reads half of it.
fn replaced(path: &Path, content: &str) -> std::io::Result<()> {
    // Nothing is left half done under the lock, so one that a panic poisoned serves on.
    let _alone = WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    if std::fs::read_to_string(path).is_ok_and(|now| now == content) {
        return Ok(());
    }
    let aside = path.with_extension("new");
    std::fs::write(&aside, content)?;
    std::fs::rename(&aside, path)
}

fn removed(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn logged(what: &str, done: std::io::Result<()>) {
    if let Err(error) = done {
        tracing::warn!(%error, "{what} failed; some programs won't trust a keyed host's certificate");
    }
}

#[cfg(test)]
#[path = "install_ca_tests.rs"]
mod tests;
