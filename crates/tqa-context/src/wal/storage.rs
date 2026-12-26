//! Private files and staged rewrites, with a lock inode that is never replaced.
use super::WalError;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use tqa_types::{Seq, ServerFrame};

/// How a rewrite's copy beside the log is named.
const COPY: &str = ".events-";

pub(super) fn open(directory: &Path) -> Result<(File, File), WalError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(directory)?;
    #[cfg(unix)]
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
    let lock = private_file(&directory.join(".lock"), false)?;
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => WalError::Locked,
        TryLockError::Error(error) => WalError::Io(error),
    })?;
    remove_copies(directory);
    let file = private_file(&directory.join("events.jsonl"), false)?;
    Ok((lock, file))
}
/// Removes the copies of rewrites that a process didn't live to finish (CTX-E-012). The lock is held, so none is in use;
/// the log itself is whole without them. One that can't be removed is only in the way of its own name: [`stage`] takes
/// another.
fn remove_copies(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(COPY) {
            let _ = fs::remove_file(entry.path());
        }
    }
}
fn private_file(path: &Path, exclusive: bool) -> Result<File, WalError> {
    if let Ok(metadata) = fs::symlink_metadata(path)
        && !metadata.is_file()
    {
        return Err(WalError::Corrupt);
    }
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(!exclusive)
        .create_new(exclusive);
    #[cfg(unix)]
    options.mode(0o600);
    let file = options.open(path)?;
    #[cfg(unix)]
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
}
/// A new, empty copy under a name nothing has.
fn copy(directory: &Path) -> Result<(File, PathBuf), WalError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let path = directory.join(format!(
            "{COPY}{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if fs::symlink_metadata(&path).is_err() {
            return Ok((private_file(&path, true)?, path));
        }
    }
}
pub(super) fn stage(
    directory: &Path,
    records: &[(Seq, ServerFrame)],
) -> Result<(File, PathBuf), WalError> {
    let (mut file, path) = copy(directory)?;
    let result = (|| {
        for (_, frame) in records {
            file.write_all(&super::record::encode(frame)?)?;
        }
        file.sync_data()?;
        Ok::<_, WalError>(())
    })();
    if result.is_err() {
        fs::remove_file(&path)?;
    }
    result?;
    Ok((file, path))
}
