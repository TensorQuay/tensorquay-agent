//! Bounded workspace walks: the fork copy and the size measurement. Blocking; callers run them on the
//! blocking pool. The source is a directory a sandbox writes to, so it is walked one directory descriptor at a time
//! with `O_NOFOLLOW`: a link (or anything swapped in for an entry while the walk runs) is never followed. A link is
//! copied as a link; other special files are skipped. Each file is written under a temporary name and renamed, so a
//! fork never shows a half-written file. An entry that can't be copied is left out and counted ([`LeftOut`]): only the
//! bounds, a full disk and what the gateway itself lacks end a copy.
use super::{
    flushed::{Disk, Kernel, Together},
    left_out::{LeftOut, Reason},
};
use rustix::{
    fs::{self as sys, AtFlags, FileType, Mode, OFlags},
    io::Errno,
};
use std::{
    cell::Cell,
    ffi::OsStr,
    fs,
    io::{self, Read, Seek},
    os::{
        fd::OwnedFd,
        unix::{
            ffi::OsStrExt,
            fs::{OpenOptionsExt as _, PermissionsExt as _},
        },
    },
    path::{Path, PathBuf},
    rc::Rc,
};

const DIRECTORY: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::RDONLY);
// Non-blocking, so a FIFO swapped in for a file cannot stall the walk.
const FILE: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

/// The deepest directory a walk enters. A walk holds one open descriptor per level of the path it is in (never one
/// per pending directory), so this bounds the descriptors a workspace's shape can make the gateway hold.
pub(crate) const MAX_DEPTH: usize = 256;

/// Bounds for one walk: regular-file bytes (the quota) and directory entries.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub bytes: u64,
    pub entries: u64,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CopyError {
    /// The quota, the entry bound or the depth bound would be exceeded.
    #[error("the workspace quota, entry bound or depth bound would be exceeded")]
    Exceeded,
    #[error("workspace I/O failed")]
    Io(#[from] std::io::Error),
}

impl From<Errno> for CopyError {
    fn from(errno: Errno) -> Self {
        Self::Io(errno.into())
    }
}

/// One walk's running totals.
struct Walk {
    limits: Limits,
    bytes: u64,
    entries: u64,
    /// Whether bytes count against the limit (a copy) or are only reported (a measurement).
    bound_bytes: bool,
}

impl Walk {
    const fn new(limits: Limits, bound_bytes: bool) -> Self {
        Self {
            limits,
            bytes: 0,
            entries: 0,
            bound_bytes,
        }
    }

    const fn entry(&mut self) -> Result<(), CopyError> {
        self.entries += 1;
        if self.entries > self.limits.entries {
            return Err(CopyError::Exceeded);
        }
        Ok(())
    }

    const fn file(&mut self, length: u64) -> Result<(), CopyError> {
        self.bytes = self.bytes.saturating_add(length);
        if self.bound_bytes && self.bytes > self.limits.bytes {
            return Err(CopyError::Exceeded);
        }
        Ok(())
    }
}

/// An open directory of a walk; the walk counts how many it holds at once (at most one per level of its path).
struct Opened {
    fd: OwnedFd,
    open: Rc<Cell<(usize, usize)>>,
}

impl Opened {
    /// Opens `name` in `parent` (or `root` from the working directory) as a directory, never following a link.
    fn at(
        parent: Option<&OwnedFd>,
        name: &[u8],
        open: &Rc<Cell<(usize, usize)>>,
    ) -> Result<Self, Errno> {
        let fd = match parent {
            Some(parent) => sys::openat(parent, name, DIRECTORY, Mode::empty()),
            None => sys::openat(sys::CWD, name, DIRECTORY, Mode::empty()),
        }?;
        let (now, peak) = open.get();
        open.set((now + 1, peak.max(now + 1)));
        Ok(Self {
            fd,
            open: Rc::clone(open),
        })
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let (now, peak) = self.open.get();
        self.open.set((now.saturating_sub(1), peak));
    }
}

/// A directory still to walk: its parent (kept open only while it has pending children), its name, its depth, and
/// where a copy puts it.
struct Pending {
    parent: Rc<Opened>,
    name: Vec<u8>,
    depth: usize,
    to: PathBuf,
}

/// The pending child `name` of `parent`, refused past the depth bound.
fn descend(
    parent: &Rc<Opened>,
    name: Vec<u8>,
    depth: usize,
    to: PathBuf,
) -> Result<Pending, CopyError> {
    if depth >= MAX_DEPTH {
        return Err(CopyError::Exceeded);
    }
    Ok(Pending {
        parent: Rc::clone(parent),
        name,
        depth: depth + 1,
        to,
    })
}

/// The next pending directory of a measurement, opened; its parent closes once no other child needs it. One that is gone
/// or no longer a directory since it was listed is passed over. `None` when the walk is done.
fn next(
    pending: &mut Vec<Pending>,
    open: &Rc<Cell<(usize, usize)>>,
) -> Result<Option<(Rc<Opened>, usize)>, CopyError> {
    while let Some(child) = pending.pop() {
        match Opened::at(Some(&child.parent.fd), &child.name, open) {
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => {}
            opened => return Ok(Some((Rc::new(opened?), child.depth))),
        }
    }
    Ok(None)
}

/// What a copy took, and what it is without.
#[derive(Debug, Default)]
pub(crate) struct Copied {
    /// The regular files' bytes.
    pub bytes: u64,
    pub left_out: LeftOut,
    /// The copy's disk refused a file's permissions.
    pub no_permissions: bool,
}

/// Why an entry wasn't copied.
enum Fault {
    /// The entry's own: it is left out, and the copy goes on.
    Entry(Reason),
    /// The copy's: it ends.
    End(CopyError),
}

impl Fault {
    /// Reading the source failed.
    fn source(errno: Errno) -> Self {
        Reason::of_source(errno).map_or_else(|| Self::End(errno.into()), Self::Entry)
    }

    /// The same, as the standard library has it.
    fn reading(error: &io::Error) -> Self {
        match Errno::from_io_error(error) {
            Some(errno) => Self::source(errno),
            None => Self::Entry(Reason::Disk),
        }
    }

    /// Making an entry in the copy failed.
    fn target(error: io::Error) -> Self {
        Reason::of_target(&error).map_or_else(|| Self::End(error.into()), Self::Entry)
    }
}

/// Copies the tree under `source` into the existing, gateway-created directory `target`.
///
/// # Errors
/// `Exceeded` past the byte, entry or depth bound; an I/O failure that isn't one entry's: a source that can't be listed or
/// of which nothing comes over, a full disk. The caller removes a partial target.
pub(crate) fn copy_tree(source: &Path, target: &Path, limits: Limits) -> Result<Copied, CopyError> {
    copy_walk_to(source, target, limits, &mut Kernel).map(|(copied, _)| copied)
}

/// [`copy_tree`] onto `disk`, which takes the files a step at a time; also returns the most directories the walk held open
/// at once.
fn copy_walk_to(
    source: &Path,
    target: &Path,
    limits: Limits,
    disk: &mut impl Disk,
) -> Result<(Copied, usize), CopyError> {
    let open = Rc::new(Cell::new((0, 0)));
    let root = Opened::at(None, source.as_os_str().as_bytes(), &open)?;
    let mut copying = Copying::new(target, limits, disk);
    let mut pending: Vec<Pending> = Vec::new();
    copying.directory(&Rc::new(root), (0, target), &mut pending)?;
    while let Some(child) = pending.pop() {
        match Opened::at(Some(&child.parent.fd), &child.name, &open) {
            Ok(opened) => {
                copying.directory(&Rc::new(opened), (child.depth, &child.to), &mut pending)?;
            }
            // Gone since it was listed: it isn't there any more, as any entry.
            Err(Errno::NOENT) => {}
            Err(errno) => copying.leave(&child.to, Fault::source(errno))?,
        }
    }
    Ok((copying.finish()?, open.get().1))
}

/// A copy being made.
struct Copying<'a, D> {
    target: &'a Path,
    walk: Walk,
    files: Together<'a, D>,
    /// Whether any file or link came over.
    any: bool,
    left_out: LeftOut,
    no_permissions: bool,
}

impl<'a, D: Disk> Copying<'a, D> {
    fn new(target: &'a Path, limits: Limits, disk: &'a mut D) -> Self {
        Self {
            target,
            walk: Walk::new(limits, true),
            files: Together::new(disk),
            any: false,
            left_out: LeftOut::default(),
            no_permissions: false,
        }
    }

    /// Leaves the entry out that would be at `path` in the copy, or ends the copy with its failure.
    fn leave(&mut self, path: &Path, fault: Fault) -> Result<(), CopyError> {
        match fault {
            Fault::Entry(why) => {
                let path = path.strip_prefix(self.target).unwrap_or(path);
                self.left_out.add(path, why);
                Ok(())
            }
            Fault::End(error) => Err(error),
        }
    }

    /// Copies the entries of `directory`, `depth` levels down, to `to`; its own directories are made and go to `pending`.
    fn directory(
        &mut self,
        directory: &Rc<Opened>,
        (depth, to): (usize, &Path),
        pending: &mut Vec<Pending>,
    ) -> Result<(), CopyError> {
        let (found, broke) = self.entries(&directory.fd, to)?;
        match broke {
            // The source itself can't be listed: that is no copy.
            Some(errno) if depth == 0 => return Err(errno.into()),
            Some(errno) => self.leave(to, Fault::source(errno))?,
            None => {}
        }
        let temporary = to.join(free_name(&found));
        for (name, kind) in found {
            self.walk.entry()?;
            let path = to.join(OsStr::from_bytes(&name));
            let done = match kind {
                FileType::Directory => {
                    let child = descend(directory, name, depth, path.clone())?;
                    fs::create_dir(&path)
                        .map(|()| pending.push(child))
                        .map_err(Fault::target)
                }
                FileType::Symlink => self.link(&directory.fd, &name, &path),
                FileType::RegularFile => self.file(&directory.fd, &name, (&temporary, &path)),
                _ => Ok(()),
            };
            if let Err(fault) = done {
                self.leave(&path, fault)?;
            }
        }
        Ok(())
    }

    /// The entries of an open directory, with their types as seen without following links, and the failure that ended the
    /// list before its end, if one did.
    fn entries(&mut self, directory: &OwnedFd, to: &Path) -> Result<Listed, CopyError> {
        let mut found = Vec::new();
        let listed = match sys::Dir::read_from(directory) {
            Ok(listed) => listed,
            Err(errno) => return Ok((found, Some(errno))),
        };
        for entry in listed {
            let entry = match entry {
                Ok(entry) => entry,
                Err(errno) => return Ok((found, Some(errno))),
            };
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            match sys::statat(directory, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => found.push((name.to_vec(), FileType::from_raw_mode(stat.st_mode))),
                // An entry removed since it was listed (a running workspace) is simply not there any more.
                Err(Errno::NOENT) => {}
                Err(errno) => {
                    self.leave(&to.join(OsStr::from_bytes(name)), Fault::source(errno))?;
                }
            }
        }
        Ok((found, None))
    }

    /// Copies one link as a link.
    fn link(&mut self, directory: &OwnedFd, name: &[u8], path: &Path) -> Result<(), Fault> {
        let link = match sys::readlinkat(directory, name, Vec::new()) {
            Err(Errno::NOENT) => return Ok(()),
            link => link.map_err(Fault::source)?,
        };
        std::os::unix::fs::symlink(OsStr::from_bytes(link.as_bytes()), path)
            .map_err(Fault::target)?;
        self.any = true;
        Ok(())
    }

    /// Copies one regular file, opened without following links and checked again once open.
    fn file(
        &mut self,
        directory: &OwnedFd,
        name: &[u8],
        paths: (&Path, &Path),
    ) -> Result<(), Fault> {
        let file = match sys::openat(directory, name, FILE, Mode::empty()) {
            Err(Errno::NOENT) => return Ok(()),
            file => file.map_err(Fault::source)?,
        };
        let stat = sys::fstat(&file).map_err(Fault::source)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            // Swapped for something else since it was listed: skip it, as any special file.
            return Ok(());
        }
        let length = u64::try_from(stat.st_size).unwrap_or(0);
        self.take(fs::File::from(file), (length, stat.st_mode), paths)
    }

    /// Copies the first `length` bytes of `input`, the length the file had when it was opened: what a build adds to its log
    /// meanwhile counts neither against the quota nor as a reason to follow it. The copy gets the file's `mode`.
    fn take(
        &mut self,
        mut input: impl Read + Seek,
        (length, mode): (u64, u32),
        (temporary, path): (&Path, &Path),
    ) -> Result<(), Fault> {
        let before = self.walk.bytes;
        // Checked before copying, so one large file cannot overshoot the quota.
        self.walk.file(length).map_err(Fault::End)?;
        let done = self
            .write(&mut input, (length, mode), temporary)
            .and_then(|copied| {
                fs::rename(temporary, path)
                    .map(|()| copied)
                    .map_err(Fault::target)
            });
        // A file left out costs nothing, and one that became shorter only what it had.
        self.walk.bytes = before + done.as_ref().copied().unwrap_or(0);
        if let Err(Fault::Entry(_)) = &done {
            gone(temporary).map_err(|error| Fault::End(error.into()))?;
        }
        done?;
        self.any = true;
        Ok(())
    }

    /// Writes the first `length` bytes of `input` into the new file `temporary`; answers how many there were.
    fn write(
        &mut self,
        input: &mut (impl Read + Seek),
        (length, mode): (u64, u32),
        temporary: &Path,
    ) -> Result<u64, Fault> {
        let output = self.created(temporary, mode).map_err(Fault::target)?;
        let error = match self.files.copy(&mut input.by_ref().take(length), output) {
            Ok(copied) => return Ok(copied),
            Err(error) => error,
        };
        // A flush holds files that were copied before this one too: whatever it says, it is never this one's.
        let full = matches!(
            Errno::from_io_error(&error),
            Some(Errno::NOSPC | Errno::DQUOT)
        );
        if full || self.files.lost() {
            return Err(Fault::End(error.into()));
        }
        // The kernel copies by itself and doesn't say which side failed: once more, each read and write on its own. That
        // is also the second try which a shared folder sometimes needs.
        gone(temporary).map_err(|error| Fault::End(error.into()))?;
        input.rewind().map_err(|error| Fault::reading(&error))?;
        let output = self.created(temporary, mode).map_err(Fault::target)?;
        let mut watched = Watched {
            input: input.by_ref().take(length),
            failed: None,
        };
        let copied = self.files.copy(&mut watched, output);
        copied.map_err(|error| watched.failed.unwrap_or_else(|| Fault::End(error.into())))
    }

    /// The new file `temporary` with the permission bits of `mode`, whatever the server's umask is: a program stays one, and
    /// a key stays its owner's. Never setuid, setgid or sticky.
    fn created(&mut self, temporary: &Path, mode: u32) -> io::Result<fs::File> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(temporary)?;
        // A disk without permissions refuses this, for every file: the copy is as good there as it can be.
        let set = file.set_permissions(fs::Permissions::from_mode(mode & 0o777));
        self.no_permissions |= set.is_err();
        Ok(file)
    }

    /// Flushes what is left; the copy's outcome.
    fn finish(mut self) -> Result<Copied, CopyError> {
        self.files.finish()?;
        // A source of which nothing came over isn't an empty folder.
        if !self.any && self.left_out.count() > 0 {
            return Err(io::Error::other("nothing of the source could be copied").into());
        }
        Ok(Copied {
            bytes: self.walk.bytes,
            left_out: self.left_out,
            no_permissions: self.no_permissions,
        })
    }
}

/// The entries of a directory, and what ended the list before its end.
type Listed = (Vec<(Vec<u8>, FileType)>, Option<Errno>);

/// A short name for the copy's temporary file that none of `found` has: one made of an entry's own name would be too long
/// from 246 bytes on.
fn free_name(found: &[(Vec<u8>, FileType)]) -> String {
    let mut name = ".tqa-copy".to_owned();
    while found.iter().any(|(taken, _)| taken == name.as_bytes()) {
        name.push('_');
    }
    name
}

/// Removes the copy's own temporary file, if it was made.
fn gone(temporary: &Path) -> io::Result<()> {
    match fs::remove_file(temporary) {
        // Not made, as the folder's own path is too long.
        Err(error)
            if !matches!(
                Errno::from_io_error(&error),
                Some(Errno::NOENT | Errno::NAMETOOLONG)
            ) =>
        {
            Err(error)
        }
        _ => Ok(()),
    }
}

/// A source that keeps its own failure, so that it isn't taken for the copy's.
struct Watched<R> {
    input: R,
    failed: Option<Fault>,
}

impl<R: Read> Read for Watched<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.input.read(buffer).inspect_err(|error| {
            // An interrupted read is tried again by the copy.
            if error.kind() != io::ErrorKind::Interrupted {
                self.failed = Some(Fault::reading(error));
            }
        })
    }
}

/// What one entry costs the workspace's disk: its allocated blocks, and for a regular file at least its length (a
/// sparse file counts its full length). The same charge applies between runs and during one (GW-U-053).
fn charged(stat: &sys::Stat) -> u64 {
    let blocks = u64::try_from(stat.st_blocks)
        .unwrap_or(0)
        .saturating_mul(512);
    if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile {
        blocks.max(u64::try_from(stat.st_size).unwrap_or(0))
    } else {
        blocks
    }
}

/// The bytes charged for everything under `root` (see `charged`), walking at most `limits.entries` entries and never
/// following a link.
///
/// # Errors
/// `Exceeded` past the entry or depth bound, or the first I/O failure.
pub(crate) fn measure(root: &Path, limits: Limits) -> Result<u64, CopyError> {
    measure_walk(root, limits, false).map(|(bytes, _)| bytes)
}

/// `measure` that stops as soon as the charge passes `limits.bytes`: a live check needs only to know a workspace is
/// past its hard limit, not by how much, so an oversized tree is not walked to its end.
///
/// # Errors
/// `Exceeded` past the byte, entry or depth bound, or the first I/O failure.
pub(crate) fn measure_within(root: &Path, limits: Limits) -> Result<u64, CopyError> {
    measure_walk(root, limits, true).map(|(bytes, _)| bytes)
}

/// `measure` (or `measure_within` when `bound_bytes`), also returning the most directories held open at once.
fn measure_walk(root: &Path, limits: Limits, bound_bytes: bool) -> Result<(u64, usize), CopyError> {
    let mut walk = Walk::new(limits, bound_bytes);
    let open = Rc::new(Cell::new((0, 0)));
    let root = Opened::at(None, root.as_os_str().as_bytes(), &open)?;
    let mut current = Some((Rc::new(root), 0));
    let mut pending: Vec<Pending> = Vec::new();
    while let Some((directory, depth)) = match current.take() {
        Some(current) => Some(current),
        None => next(&mut pending, &open)?,
    } {
        for entry in sys::Dir::read_from(&directory.fd)? {
            let entry = entry?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            walk.entry()?;
            let stat = match sys::statat(&directory.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
                Err(Errno::NOENT) => continue,
                stat => stat?,
            };
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => {
                    walk.file(charged(&stat))?;
                    pending.push(descend(
                        &directory,
                        name.to_bytes().to_vec(),
                        depth,
                        PathBuf::new(),
                    )?);
                }
                _ => walk.file(charged(&stat))?,
            }
        }
    }
    Ok((walk.bytes, open.get().1))
}

#[cfg(test)]
#[path = "copy_living_tests.rs"]
mod living_tests;
#[cfg(test)]
#[path = "copy_tests.rs"]
mod tests;
