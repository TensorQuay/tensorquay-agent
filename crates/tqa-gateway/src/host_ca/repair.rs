//! What a rotation of the install CA leaves when it stops part-way, put right at the next start or command; and the lock
//! that keeps a start and the command apart. Every file is written whole or not at all, so which files are there says
//! where a rotation stopped.
use super::{
    Authority, CERTIFICATE, ISSUING, KEY, PREVIOUS_CERTIFICATE, PREVIOUS_KEY, ROTATED, create,
    exists, forget_previous, remove, sync_directory, write_time,
};
use crate::GatewayError;
use std::{fs::TryLockError, path::Path, time::Duration};
use time::OffsetDateTime;

const LOCK: &str = "host-ca.lock";
/// How often a lock another program holds is tried again.
const LOCK_EVERY: Duration = Duration::from_millis(50);

/// Files that no rotation leaves and nothing here can put right.
const UNKNOWN: GatewayError = GatewayError::Configuration(
    "the host keys CA's files are incomplete in a way no rotation leaves: restore its directory from a backup of it, \
     or move every host-ca file out of it, and the next start makes a new CA",
);

/// What was found and done, in the words of the log.
pub(super) const UNDONE: &str = "undone";
pub(super) const FINISHED: &str = "finished";
const LONE_FILE: &str = "a lone previous file forgotten";
const MIXED_CURRENT: &str = "a mixed current pair replaced";
const MIXED_PREVIOUS: &str = "a mixed previous pair forgotten";
const TIME_WRITTEN: &str = "rotation time written";
const LONE_TIME: &str = "a lone time forgotten";

/// Puts a rotation that stopped part-way right, and says in the log what it found and did. Answers what it did.
///
/// # Errors
/// Files no rotation leaves, an unreadable key or certificate, or a file that can't be written.
pub(super) async fn repair(
    directory: &Path,
    now: OffsetDateTime,
) -> Result<Vec<&'static str>, GatewayError> {
    let path = |name: &str| directory.join(name);
    let mut there = Vec::new();
    for name in [
        KEY,
        CERTIFICATE,
        PREVIOUS_KEY,
        PREVIOUS_CERTIFICATE,
        ROTATED,
        ISSUING,
    ] {
        if exists(&path(name)).await? {
            there.push(name);
        }
    }
    let has = |name: &str| there.contains(&name);
    let (mut key, certificate) = (has(KEY), has(CERTIFICATE));
    let (previous_key, mut previous_certificate) = (has(PREVIOUS_KEY), has(PREVIOUS_CERTIFICATE));
    let mut did = Vec::new();
    if key && !certificate && !previous_key && previous_certificate {
        // Only the certificate had moved.
        tokio::fs::rename(path(PREVIOUS_CERTIFICATE), path(CERTIFICATE))
            .await
            .map_err(|_| GatewayError::SecretUnavailable)?;
        sync_directory(directory).await?;
        previous_certificate = false;
        did.push(UNDONE);
    } else if !key && previous_key && previous_certificate {
        // Both had moved; the new CA wasn't whole.
        if !has(ROTATED) {
            write_time(&path(ROTATED), now).await?;
        }
        remove(&path(ISSUING)).await?;
        create(directory, now).await?;
        key = true;
        did.push(FINISHED);
    } else if (key && !certificate) || (!key && (previous_key || previous_certificate)) {
        tracing::error!(found = %there.join(", "), "the host keys CA's files are incomplete in a way no rotation leaves");
        return Err(UNKNOWN);
    }
    if key && previous_key != previous_certificate {
        // The previous CA was being forgotten: a key or a certificate alone is of use to nobody.
        forget_previous(directory).await?;
        did.push(LONE_FILE);
    } else if key {
        if !Authority::belongs_together(&path(KEY), &path(CERTIFICATE)).await? {
            // Two were made at once. No sandbox trusts a leaf of it, so a new one takes nothing from any; those there are
            // keep the previous CA, if there is one.
            remove(&path(ISSUING)).await?;
            create(directory, now).await?;
            did.push(MIXED_CURRENT);
        }
        if !previous_key {
            if has(ROTATED) || has(ISSUING) {
                forget_previous(directory).await?;
                did.push(LONE_TIME);
            }
        } else if !Authority::belongs_together(&path(PREVIOUS_KEY), &path(PREVIOUS_CERTIFICATE))
            .await?
        {
            forget_previous(directory).await?;
            did.push(MIXED_PREVIOUS);
        } else if !has(ROTATED) && !did.contains(&FINISHED) {
            // Releases before this one don't start without it.
            write_time(&path(ROTATED), now).await?;
            did.push(TIME_WRITTEN);
        }
    }
    if !did.is_empty() {
        tracing::warn!(found = %there.join(", "), did = %did.join(", "),
            "a host keys CA rotation stopped part-way was repaired");
    }
    Ok(did)
}

/// Keeps every other start and `rotate-host-ca` off the CA's files until it is dropped or the process ends. Tried for
/// `wait`. None on a file system without locks, where a start goes on without one, as it did before there was one.
///
/// # Errors
/// Another program holds it, or the file can't be made.
pub(super) async fn lock(
    directory: &Path,
    wait: Duration,
) -> Result<Option<std::fs::File>, GatewayError> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let path = directory.join(LOCK);
    let file = tokio::task::spawn_blocking(move || {
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
    })
    .await
    .map_err(|_| GatewayError::SecretUnavailable)?
    .map_err(|_| GatewayError::SecretUnavailable)?;
    let began = tokio::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if began.elapsed() < wait => {
                tokio::time::sleep(LOCK_EVERY).await;
            }
            Err(TryLockError::WouldBlock) => {
                return Err(GatewayError::Configuration(
                    "the host keys CA is in use: a gateway is starting or rotate-host-ca runs; nothing was changed, \
                     try again in a moment",
                ));
            }
            Err(TryLockError::Error(error)) => {
                tracing::warn!(%error, "the host keys CA's directory can't be locked; going on without a lock");
                return Ok(None);
            }
        }
    }
}
