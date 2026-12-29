//! Content-addressed copies of snapshotted text files: `<sha256 hex>` under the workspace's changes directory, so a
//! file that did not change between snapshots is stored once. Gateway storage, never inside the workspace.
use crate::GatewayError;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
use tqa_tools::workspace_tree::manifest::hex;

#[cfg(test)]
#[path = "blobs_tests.rs"]
mod tests;

pub(crate) struct Blobs {
    directory: PathBuf,
}

/// Copies being written and flushed at once, in the whole gateway: the disk takes many flushes in one go, where one after
/// another each waits for a go of its own. Never more of them are open.
const AT_ONCE: usize = 16;
/// The contents a snapshot holds before it stores them together, by number and by bytes: a batch of the runtime's.
const HELD: usize = 64;
const HELD_BYTES: usize = 4 << 20;

/// Longer than any copy is on its way from its file to its name: a request may take 10 seconds.
const STORING: Duration = Duration::from_mins(10);

static PLACES: Places = Places::new(AT_ONCE);

/// Places for copies being stored; a snapshot waits for one.
struct Places {
    free: Mutex<usize>,
    freed: Condvar,
}

struct Place<'places>(&'places Places);

impl Places {
    const fn new(free: usize) -> Self {
        Self {
            free: Mutex::new(free),
            freed: Condvar::new(),
        }
    }

    fn take(&self) -> Place<'_> {
        let free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let mut free = self
            .freed
            .wait_while(free, |free| *free == 0)
            .unwrap_or_else(PoisonError::into_inner);
        *free -= 1;
        Place(self)
    }

    fn try_take(&self) -> Option<Place<'_>> {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        *free = free.checked_sub(1)?;
        Some(Place(self))
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.0.freed.notify_one();
    }
}

/// A copy written aside and flushed: all of its bytes are on the disk, under a name no reader looks for.
struct Aside {
    aside: PathBuf,
    path: PathBuf,
}

impl Aside {
    fn write(directory: &Path, hash: &str, bytes: &[u8]) -> std::io::Result<Self> {
        let aside = directory.join(format!(".{hash}.{}", uuid::Uuid::now_v7()));
        let mut file = fs::File::create_new(&aside)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        let path = directory.join(hash);
        Ok(Self { aside, path })
    }

    fn name(self) -> std::io::Result<()> {
        fs::rename(self.aside, self.path)
    }
}

/// The copies of one snapshot on their way into the store. Each is written, flushed and only then named, so a reader never
/// sees a partial one, also after the host lost its power. Many are stored at once: 3,000 small files flushed one after
/// another took longer than a request may (GW-U-330). [`Copies::finish`] stores the last of them.
pub(crate) struct Copies {
    directory: PathBuf,
    places: &'static Places,
    held: Vec<(String, Vec<u8>)>,
    bytes: usize,
    named: bool,
}

impl Copies {
    fn new(directory: PathBuf, places: &'static Places) -> Self {
        Self {
            directory,
            places,
            held: Vec::new(),
            bytes: 0,
            named: false,
        }
    }

    /// Takes `bytes`, to be stored once under their hash.
    ///
    /// # Errors
    /// Host I/O failures, also of copies added before.
    pub(crate) fn add(&mut self, bytes: Vec<u8>) -> Result<(), GatewayError> {
        let hash = hex(&Sha256::digest(&bytes));
        if self.directory.join(&hash).is_file() {
            return Ok(());
        }
        self.bytes += bytes.len();
        self.held.push((hash, bytes));
        if self.held.len() >= HELD || self.bytes >= HELD_BYTES {
            self.store()?;
        }
        Ok(())
    }

    /// Stores what is still held, then flushes the folder once, so the names last as well.
    ///
    /// # Errors
    /// Host I/O failures: one copy that can't be stored fails them all.
    pub(crate) fn finish(mut self) -> Result<(), GatewayError> {
        self.store()?;
        if self.named {
            fs::File::open(&self.directory)?.sync_all()?;
        }
        Ok(())
    }

    fn store(&mut self) -> Result<(), GatewayError> {
        let held = std::mem::take(&mut self.held);
        self.bytes = 0;
        if held.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(&self.directory)?;
        self.named = true;
        // The places come before the threads: a snapshot waits for one, which this thread uses itself, and starts another
        // thread only for a place that is free, so all snapshots of the gateway together never start more than there are.
        let mut places = vec![self.places.take()];
        while places.len() < held.len()
            && let Some(place) = self.places.try_take()
        {
            places.push(place);
        }
        let next = AtomicUsize::new(0);
        let store = || -> std::io::Result<()> {
            while let Some((hash, bytes)) = held.get(next.fetch_add(1, Ordering::Relaxed)) {
                Aside::write(&self.directory, hash, bytes)?.name()?;
            }
            Ok(())
        };
        thread::scope(|scope| {
            // One the system refuses is done without: those that run take its share.
            let helpers: Vec<_> = (1..places.len())
                .map_while(|_| thread::Builder::new().spawn_scoped(scope, store).ok())
                .collect();
            let mut stored = store();
            for helper in helpers {
                let helped = helper.join().map_err(|_| GatewayError::Io)?;
                stored = stored.and(helped);
            }
            Ok(stored?)
        })
        // The places are free again only now, once every thread has ended.
    }
}

impl Blobs {
    pub(crate) const fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    /// Takes the copies of one snapshot.
    pub(crate) fn copies(&self) -> Copies {
        Copies::new(self.directory.clone(), &PLACES)
    }

    /// Stores `bytes` and returns their hash.
    #[cfg(test)]
    pub(crate) fn put(&self, bytes: &[u8]) -> Result<String, GatewayError> {
        let mut copies = self.copies();
        copies.add(bytes.to_vec())?;
        copies.finish()?;
        Ok(hex(&Sha256::digest(bytes)))
    }

    /// Whether a copy of `hash` is stored.
    pub(crate) fn contains(&self, hash: &str) -> bool {
        hash.len() == 64
            && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            && self.directory.join(hash).is_file()
    }

    /// Reads one copy.
    ///
    /// # Errors
    /// `404` for anything but a stored hash; host I/O failures.
    pub(crate) fn get(&self, hash: &str) -> Result<Vec<u8>, GatewayError> {
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(GatewayError::NotFound);
        }
        fs::read(self.directory.join(hash)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                GatewayError::NotFound
            } else {
                GatewayError::from(error)
            }
        })
    }

    /// Removes every copy (and interrupted write) that `keep` does not name. A copy that lies aside for less than
    /// [`STORING`] is left: a look at the live files may be storing it, and would find it gone when it names it.
    ///
    /// # Errors
    /// Host I/O failures.
    pub(crate) fn prune(&self, keep: &HashSet<String>) -> Result<(), GatewayError> {
        let entries = match fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let keep = entry
                .file_name()
                .to_str()
                .is_some_and(|name| keep.contains(name));
            if keep || being_stored(&entry) {
                continue;
            }
            match fs::remove_file(entry.path()) {
                // Another tidying was first.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                removed => removed?,
            }
        }
        Ok(())
    }
}

/// Whether a copy lies aside and may still get its name.
fn being_stored(entry: &fs::DirEntry) -> bool {
    entry.file_name().to_string_lossy().starts_with('.')
        && entry
            .metadata()
            .and_then(|about| about.modified())
            // A time ahead of the clock counts as new.
            .is_ok_and(|written| written.elapsed().map_or(true, |age| age < STORING))
}
