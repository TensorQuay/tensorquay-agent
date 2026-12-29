//! Uploads the gateway keeps for a microVM workspace while no sandbox on it is live (ADR-0030's amendment of 6 Dec
//! 2026): a person's upload never waits for a sandbox place. An upload is kept under
//! `<storage>/staged/<workspace>/uploads/` with Docker's rules, and copied into the workspace through its runtime,
//! oldest first, before the gateway next uses a live sandbox on it: before a user message is delivered and before a
//! person's files request is answered. A ledger beside the kept files says what the workspace's `uploads/` held when the
//! gateway last listed it (names a kept upload avoids, and the upload space they use), and which kept names the
//! runtime stored under another name, until a message attaches them.
use std::{
    collections::{BTreeMap, BTreeSet},
    os::fd::AsFd,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use futures::Stream;
use rustix::fs::{self as sys, AtFlags};
use serde::{Deserialize, Serialize};
use tqa_tools::workspace_tree::{
    path::{self as tree, Kind},
    upload::TEMPORARY_PREFIX,
};
use tqa_types::{ClientFrame, ConversationId, UploadedFile};
use uuid::Uuid;

use super::{
    changes::{linked::Via, store},
    endpoints::blocking,
    upload::{self, DIRECTORY, Limits, Stored},
};
use crate::{GatewayConfig, GatewayError, storage::Storage};

#[cfg(test)]
#[path = "kept_tests.rs"]
mod tests;

/// How long a kept name keeps naming the file the runtime stored it as.
const ALIAS_SECONDS: u64 = 7 * 24 * 3600;
/// The ledger, beside `uploads/`.
const LEDGER: &str = "ledger.json";
/// Bytes read from a kept file per piece handed to the link.
const PIECE: usize = tqa_types::WORKSPACE_CHUNK_BYTES;

/// What a workspace's `uploads/` was last seen to hold, and the kept names stored under another name.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Ledger {
    /// The regular files of `uploads/` when the gateway last listed it, by name, with their sizes.
    #[serde(default)]
    held: BTreeMap<String, u64>,
    /// A kept name the runtime stored under another name, which no message has attached yet: that name, and when
    /// (Unix seconds).
    #[serde(default)]
    aliases: BTreeMap<String, (String, u64)>,
}

impl Ledger {
    /// The ledger at `path`; none yet, or one that can't be read, is empty (it only narrows names and counts space).
    fn read(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                tracing::warn!("a kept-uploads ledger could not be read; starting it again");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Replaces the ledger at `path` whole: written beside it, then renamed over it.
    fn write(&self, path: &Path) -> Result<(), GatewayError> {
        let next = path.with_extension("json.new");
        std::fs::write(&next, serde_json::to_vec(self)?)?;
        std::fs::rename(&next, path)?;
        Ok(())
    }

    /// Drops aliases older than [`ALIAS_SECONDS`]; whether any went.
    fn forget_old(&mut self, now: u64) -> bool {
        let before = self.aliases.len();
        self.aliases
            .retain(|_, (_, at)| now.saturating_sub(*at) < ALIAS_SECONDS);
        self.aliases.len() != before
    }

    /// Records a file the runtime stored, with what `uploads/` held before it. A kept name equal to the stored one no
    /// longer names an older file: the newest file of a name is what that name attaches, as on Docker.
    fn stored(&mut self, held: BTreeMap<String, u64>, stored: &UploadedFile) {
        self.held = held;
        self.held.insert(stored.name.clone(), stored.size);
        self.aliases.remove(&stored.name);
    }

    /// Records the kept upload `name`, which the runtime stored, under its own name or another, at `now`.
    fn copied(&mut self, name: &str, held: BTreeMap<String, u64>, stored: &UploadedFile, now: u64) {
        self.stored(held, stored);
        if stored.name != name {
            self.aliases
                .insert(name.to_owned(), (stored.name.clone(), now));
        }
    }

    /// The aliases, kept name to stored name.
    fn followed(&self) -> BTreeMap<String, String> {
        self.aliases
            .iter()
            .map(|(kept, (stored, _))| (kept.clone(), stored.clone()))
            .collect()
    }

    /// Points each of a delivered message's attachments that names an aliased kept name at the stored file, and
    /// forgets each alias so used: that message carried the person's upload, and a later one naming the name means
    /// the file under it then (one the person picked from the files, say). Whether any was used.
    fn follow_once(&mut self, attachments: &mut [String]) -> bool {
        let used = follow(attachments, &self.followed());
        for name in &used {
            self.aliases.remove(name);
        }
        !used.is_empty()
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The kept uploads of the gateway's microVM workspaces.
#[derive(Clone, Copy)]
pub(crate) struct Keeper<'a> {
    pub storage: &'a Storage,
    pub pool: &'a sqlx::PgPool,
    pub config: &'a GatewayConfig,
    pub cancel: &'a tokio_util::sync::CancellationToken,
}

impl<'a> Keeper<'a> {
    pub(crate) fn of(state: &'a crate::app::State) -> Self {
        Self {
            storage: &state.storage,
            pool: &state.pool,
            config: &state.config,
            cancel: &state.cancel,
        }
    }

    fn limits(&self) -> Limits {
        Limits {
            per_file: self.config.files.upload_bytes,
            per_workspace: self.config.files.uploads_bytes,
        }
    }

    /// Keeps one upload of `workspace`: its name sanitised, never a name the workspace is known to hold or another
    /// kept upload has, within the per-file limit and the upload space left beside what the workspace holds.
    ///
    /// # Errors
    /// As [`upload::store`].
    pub(crate) async fn keep(
        &self,
        workspace: Uuid,
        name: String,
        chunks: Vec<Vec<u8>>,
    ) -> Result<Stored, GatewayError> {
        let lock = self.storage.kept_lock(workspace)?;
        let _kept = lock.lock().await;
        let directory = self.storage.staged(workspace).await?;
        let snapshot = crate::io::bounded(
            self.config.io_timeout(),
            self.cancel,
            store::latest(self.pool, workspace),
        )
        .await?;
        let storage_root = self.config.storage_root.clone();
        let limits = self.limits();
        blocking(move || {
            let known = known(&storage_root, workspace, snapshot, &directory);
            let elsewhere = known
                .values()
                .fold(0_u64, |used, size| used.saturating_add(*size));
            let limits = Limits {
                per_file: limits.per_file,
                per_workspace: limits.per_workspace.saturating_sub(elsewhere),
            };
            let root = tree::open_root(&directory)?;
            upload::store_avoiding(root.as_fd(), &name, &chunks, limits, |candidate| {
                known.contains_key(candidate)
            })
        })
        .await
    }

    /// The names of `workspace`'s kept uploads, and its aliases (kept name to stored name). Read without the
    /// workspace's lock, so a message's check never waits for a copy in progress: the ledger is replaced whole, and a
    /// kept upload copied in meanwhile is in the workspace, under its name or its alias, before the message is.
    ///
    /// # Errors
    /// Host I/O failures.
    pub(crate) async fn names(
        &self,
        workspace: Uuid,
    ) -> Result<(BTreeSet<String>, BTreeMap<String, String>), GatewayError> {
        let directory = self.storage.staged_path(workspace);
        blocking(move || {
            let mut ledger = Ledger::read(&directory.join(LEDGER));
            ledger.forget_old(now());
            let kept = listed(&directory)?
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            Ok((kept, ledger.followed()))
        })
        .await
    }

    /// Records what `uploads/` held before a file the runtime just stored, and the file.
    pub(crate) async fn record(
        &self,
        workspace: Uuid,
        held: BTreeMap<String, u64>,
        stored: &UploadedFile,
    ) {
        let recorded = async {
            let lock = self.storage.kept_lock(workspace)?;
            let _kept = lock.lock().await;
            let directory = self.storage.staged(workspace).await?;
            let stored = stored.clone();
            blocking(move || {
                let path = directory.join(LEDGER);
                let mut ledger = Ledger::read(&path);
                ledger.forget_old(now());
                ledger.stored(held, &stored);
                ledger.write(&path)
            })
            .await
        };
        if let Err(error) = recorded.await {
            tracing::warn!(workspace_id = %workspace, code = error.code(), "an upload's ledger entry was not kept");
        }
    }

    /// Copies every kept upload of `workspace` into it through `via`, oldest first, removing each once the runtime
    /// has stored it, then points `attachments` (a message being delivered, else none) at the files their kept names
    /// were stored as. A copy the workspace refuses for good (its upload space taken meanwhile by files made inside,
    /// or a lower per-file limit) keeps that upload and goes on with the next; any other failure keeps it and the
    /// later ones for the next time.
    ///
    /// # Errors
    /// Host I/O failures of the kept files or the ledger; a copy's own failure is logged.
    pub(crate) async fn copy_in(
        &self,
        workspace: Uuid,
        via: &Via<'_>,
        attachments: &mut [String],
    ) -> Result<(), GatewayError> {
        let directory = self.storage.staged_path(workspace);
        if !tokio::fs::try_exists(&directory).await.unwrap_or(false) {
            return Ok(());
        }
        let lock = self.storage.kept_lock(workspace)?;
        let _kept = lock.lock().await;
        let ledger_path = directory.join(LEDGER);
        let (mut ledger, kept) = {
            let directory = directory.clone();
            blocking(move || {
                let ledger = Ledger::read(&directory.join(LEDGER));
                sweep(&directory)?;
                Ok((ledger, listed(&directory)?))
            })
            .await?
        };
        let now = now();
        let mut changed = ledger.forget_old(now);
        for (name, size) in kept {
            let file = {
                let directory = directory.clone();
                let name = name.clone();
                blocking(move || open_kept(&directory, &name)).await?
            };
            match super::linked::upload_via(via, &name, pieces(file), self.limits(), Some(size))
                .await
            {
                Ok((stored, held)) => {
                    ledger.copied(&name, held, &stored, now);
                    // Recorded, then removed, in one blocking step that runs to its end even when the request that
                    // asked is dropped: an upload the runtime stored is never copied again, nor its alias lost.
                    let settled = (directory.clone(), ledger.clone());
                    blocking(move || settle(&settled.0, &settled.1, &name)).await?;
                    changed = false;
                }
                Err(
                    error @ (GatewayError::UploadTooLarge | GatewayError::Conflict("uploads_full")),
                ) => {
                    tracing::warn!(workspace_id = %workspace, code = error.code(),
                        "a kept upload was refused by its workspace; it stays kept, and the next ones go in");
                }
                Err(error) => {
                    tracing::warn!(workspace_id = %workspace, code = error.code(),
                        "a kept upload was not copied into its workspace; it stays kept for the next time");
                    break;
                }
            }
        }
        changed |= ledger.follow_once(attachments);
        if changed {
            blocking(move || ledger.write(&ledger_path)).await?;
        }
        Ok(())
    }

    /// Copies the kept uploads of `source`, and its ledger, to a new fork of it.
    ///
    /// # Errors
    /// Host I/O failures.
    pub(crate) async fn copy_to_fork(&self, source: Uuid, fork: Uuid) -> Result<(), GatewayError> {
        let from = self.storage.staged_path(source);
        if !tokio::fs::try_exists(&from).await.unwrap_or(false) {
            return Ok(());
        }
        let lock = self.storage.kept_lock(source)?;
        let _kept = lock.lock().await;
        let to = self.storage.staged(fork).await?;
        blocking(move || {
            let kept = listed(&from)?;
            if !kept.is_empty() {
                let root = tree::open_root(&to)?;
                drop(tqa_tools::workspace_tree::upload::directory(root.as_fd())?);
            }
            // Up to 1 GiB of them: flushed as they go, as the workspace's own copy is.
            let mut disk = tqa_sandbox::flushed::Kernel;
            let mut files = tqa_sandbox::flushed::Together::new(&mut disk);
            for (name, _) in kept {
                let mut input = std::fs::File::open(from.join(DIRECTORY).join(&name))?;
                let output = std::fs::File::create(to.join(DIRECTORY).join(&name))?;
                output.set_permissions(input.metadata()?.permissions())?;
                files.copy(&mut input, output)?;
            }
            files.finish()?;
            match std::fs::copy(from.join(LEDGER), to.join(LEDGER)) {
                Ok(_) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.into()),
            }
        })
        .await
    }

    /// [`Self::copy_in`] before a person's files request is answered: a failure is logged, never refused.
    pub(crate) async fn copy_in_for_request(&self, workspace: Uuid, via: &Via<'_>) {
        if let Err(error) = self.copy_in(workspace, via, &mut []).await {
            tracing::warn!(workspace_id = %workspace, code = error.code(), "kept uploads were not copied in");
        }
    }
}

/// Just before a user message is handed to the runtime of `id`: on a microVM workspace its kept uploads go in first,
/// and an attachment naming a kept upload the runtime stored under another name names the stored file (once: see
/// [`Ledger::follow_once`]). Logged on failure; the message is never held back.
pub(crate) async fn before_delivery(
    services: &crate::manager::Services,
    config: &GatewayConfig,
    id: &ConversationId,
    frame: &mut ClientFrame,
) {
    let ClientFrame::UserMessage { attachments, .. } = frame else {
        return;
    };
    let delivered = async {
        let conversation = crate::conversations::uuid(id)?;
        let binding = crate::io::bounded(
            config.io_timeout(),
            &services.cancel,
            crate::workspaces::of_conversation(&services.pool, conversation),
        )
        .await?;
        if !binding.block_images() {
            return Ok(());
        }
        let keeper = Keeper {
            storage: &services.storage,
            pool: &services.pool,
            config,
            cancel: &services.cancel,
        };
        let via = Via {
            links: &services.links,
            conversation: id,
            timeout: config.io_timeout(),
            cancel: &services.cancel,
        };
        keeper.copy_in(binding.id, &via, attachments).await
    };
    if let Err(error) = delivered.await {
        tracing::warn!(conversation = %id, code = error.code(), "kept uploads were not copied in before delivery");
    }
}

/// Points each attachment that names an aliased kept name at the stored file; the kept names followed.
pub(crate) fn follow(
    attachments: &mut [String],
    aliases: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut used = Vec::new();
    for attachment in attachments {
        if let Some((kept, stored)) = attachment
            .strip_prefix(&format!("{DIRECTORY}/"))
            .and_then(|name| aliases.get_key_value(name))
        {
            used.push(kept.clone());
            *attachment = format!("{DIRECTORY}/{stored}");
        }
    }
    used
}

/// The names the workspace is known to hold, with their sizes: its latest snapshot's `uploads/` files, what the ledger
/// last listed, and the aliased kept names (which still name a stored file).
fn known(
    storage_root: &Path,
    workspace: Uuid,
    snapshot: Option<Uuid>,
    directory: &Path,
) -> BTreeMap<String, u64> {
    let mut known = BTreeMap::new();
    if let Some(snapshot) = snapshot
        && let Ok(manifest) = store::Place::new(storage_root, workspace).read(snapshot)
    {
        let prefix = format!("{DIRECTORY}/");
        known.extend(manifest.files.iter().filter_map(|(path, record)| {
            path.strip_prefix(&prefix)
                .filter(|name| !name.contains('/'))
                .map(|name| (name.to_owned(), record.size))
        }));
    }
    let mut ledger = Ledger::read(&directory.join(LEDGER));
    ledger.forget_old(now());
    known.extend(ledger.held);
    for kept in ledger.aliases.into_keys() {
        known.entry(kept).or_insert(0);
    }
    known
}

/// Records `ledger` for the kept upload `name` the runtime stored, then removes that kept file.
fn settle(directory: &Path, ledger: &Ledger, name: &str) -> Result<(), GatewayError> {
    ledger.write(&directory.join(LEDGER))?;
    remove_kept(directory, name)
}

/// Removes temporary files left by uploads that never finished. Only with the workspace's lock held: no upload is
/// being kept then.
fn sweep(directory: &Path) -> Result<(), GatewayError> {
    let uploads = match open_uploads(directory) {
        Ok(uploads) => uploads,
        Err(GatewayError::NotFound) => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in tree::list(uploads.as_fd())? {
        if entry.kind == Kind::File && entry.name.starts_with(TEMPORARY_PREFIX) {
            let _ = sys::unlinkat(&uploads, entry.name.as_str(), AtFlags::empty());
        }
    }
    Ok(())
}

/// The kept uploads, oldest first (then by name), with their sizes: regular files, never a hidden one.
fn listed(directory: &Path) -> Result<Vec<(String, u64)>, GatewayError> {
    let uploads = match open_uploads(directory) {
        Ok(uploads) => uploads,
        Err(GatewayError::NotFound) => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut entries = tree::list(uploads.as_fd())?;
    entries.retain(|entry| entry.kind == Kind::File && !entry.name.starts_with('.'));
    entries.sort_by(|a, b| (a.modified, &a.name).cmp(&(b.modified, &b.name)));
    Ok(entries
        .into_iter()
        .map(|entry| (entry.name, entry.size))
        .collect())
}

fn open_uploads(directory: &Path) -> Result<std::os::fd::OwnedFd, GatewayError> {
    let root = tree::open_root(directory)?;
    Ok(tree::child_dir(root.as_fd(), DIRECTORY)?)
}

/// A kept file, opened without following a link.
fn open_kept(directory: &Path, name: &str) -> Result<tokio::fs::File, GatewayError> {
    let uploads = open_uploads(directory)?;
    let file = tree::child_file(uploads.as_fd(), name)?;
    Ok(tokio::fs::File::from_std(std::fs::File::from(file)))
}

fn remove_kept(directory: &Path, name: &str) -> Result<(), GatewayError> {
    let uploads = open_uploads(directory)?;
    sys::unlinkat(&uploads, name, AtFlags::empty()).map_err(|_| GatewayError::Io)
}

/// A kept file's bytes, in pieces of at most one wire chunk.
fn pieces(
    file: tokio::fs::File,
) -> impl Stream<Item = Result<bytes::Bytes, std::io::Error>> + Unpin {
    Box::pin(futures::stream::try_unfold(file, |mut file| async move {
        let mut buffer = vec![0; PIECE];
        let read = tokio::io::AsyncReadExt::read(&mut file, &mut buffer).await?;
        if read == 0 {
            return Ok(None);
        }
        buffer.truncate(read);
        Ok(Some((bytes::Bytes::from(buffer), file)))
    }))
}
