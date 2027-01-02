//! Large files are written no faster than the disk takes them. What a program has written and the disk hasn't taken yet
//! counts against its container's memory limit and can't be dropped; where the engine has no io controller nothing slows
//! the writer before that limit, and the kernel ends the program (seen on 27 Dec 2026: 16 MiB of its own memory, 473 MiB
//! unwritten, killed at 512 MiB). So whoever writes much flushes every [`STEP`] and gives the pages up. Blocking.
use rustix::fs as sys;
use std::{
    fs::File,
    io::{self, Read, Write},
    num::NonZeroU64,
};

/// The most a writer leaves unflushed.
pub const STEP: u64 = 8 << 20;
/// What a file takes in memory at least, however short it is.
const PAGE: u64 = 4096;

/// What takes the written bytes: the kernel, or a test that notes them.
pub trait Disk {
    /// Returns once `length` bytes of `copy` from `offset` on are on the disk; their memory is given up.
    ///
    /// # Errors
    /// The disk's failure to take them.
    fn flush(&mut self, copy: &File, offset: u64, length: u64) -> io::Result<()>;

    /// Returns once everything written to the file system that `copy` is on is on the disk.
    ///
    /// # Errors
    /// The disk's failure to take it.
    fn flush_all(&mut self, copy: &File) -> io::Result<()>;
}

/// The real disk.
#[derive(Debug, Default)]
pub struct Kernel;

impl Disk for Kernel {
    fn flush(&mut self, copy: &File, offset: u64, length: u64) -> io::Result<()> {
        copy.sync_data()?;
        if let Some(length) = NonZeroU64::new(length) {
            // They are clean now and can go at once. A refusal costs nothing: the kernel may still drop them.
            let _ = sys::fadvise(copy, offset, Some(length), sys::Advice::DontNeed);
        }
        Ok(())
    }

    fn flush_all(&mut self, copy: &File) -> io::Result<()> {
        // Clean pages can be dropped, and are where memory gets short.
        Ok(sys::syncfs(copy)?)
    }
}

/// One file written from its start to its end, in pieces of any size.
#[derive(Debug, Default)]
pub struct Steps {
    flushed: u64,
    written: u64,
}

impl Steps {
    /// Writes `bytes` behind what was written before.
    ///
    /// # Errors
    /// A failed write or flush.
    pub fn write(
        &mut self,
        out: &mut File,
        mut bytes: &[u8],
        disk: &mut impl Disk,
    ) -> io::Result<()> {
        while !bytes.is_empty() {
            let room = usize::try_from(STEP - (self.written - self.flushed)).unwrap_or(usize::MAX);
            let (now, later) = bytes.split_at(room.min(bytes.len()));
            out.write_all(now)?;
            self.written += now.len() as u64;
            bytes = later;
            if self.written - self.flushed == STEP {
                self.finish(out, disk)?;
            }
        }
        Ok(())
    }

    /// Flushes what is left; at the file's end nothing is unwritten.
    ///
    /// # Errors
    /// A failed flush.
    pub fn finish(&mut self, out: &File, disk: &mut impl Disk) -> io::Result<()> {
        if self.written > self.flushed {
            disk.flush(out, self.flushed, self.written - self.flushed)?;
            self.flushed = self.written;
        }
        Ok(())
    }
}

/// Many files, large and small: a large one goes step by step, the small ones of a step go with one flush for all of them. A
/// flush for each makes ten thousand small files wait for the disk ten thousand times: 20 seconds instead of 0.2, and
/// minutes while others write (28 Dec 2026).
#[derive(Debug)]
pub struct Together<'a, D> {
    disk: &'a mut D,
    /// The last file written since the last flush, and how much memory all of them take.
    last: Option<File>,
    held: u64,
    /// A flush failed: what it held may be lost, and no later flush that goes well says otherwise.
    lost: bool,
}

impl<'a, D: Disk> Together<'a, D> {
    /// Files onto `disk`, none held yet.
    pub fn new(disk: &'a mut D) -> Self {
        Self {
            disk,
            last: None,
            held: 0,
            lost: false,
        }
    }

    /// Copies all of `input` into the new, empty file `out`; its last bytes may be unflushed until [`Self::finish`]. Answers
    /// how many there were.
    ///
    /// # Errors
    /// A failed read, write or flush.
    pub fn copy(&mut self, input: &mut impl Read, mut out: File) -> io::Result<u64> {
        let mut copied = 0;
        let rest = loop {
            let step = io::copy(&mut input.by_ref().take(STEP), &mut out)?;
            if step < STEP {
                break step;
            }
            let flushed = self.disk.flush(&out, copied, step);
            self.noted(flushed)?;
            copied += step;
        };
        self.held += rest.next_multiple_of(PAGE).max(PAGE);
        self.last = Some(out);
        if self.held >= STEP {
            self.finish()?;
        }
        Ok(copied + rest)
    }

    /// Flushes what is still held.
    ///
    /// # Errors
    /// A failed flush.
    pub fn finish(&mut self) -> io::Result<()> {
        self.held = 0;
        match self.last.take() {
            Some(last) => {
                let flushed = self.disk.flush_all(&last);
                self.noted(flushed)
            }
            None => Ok(()),
        }
    }

    /// Whether a flush has failed. It may have held files copied before, so the whole of what is written is in doubt, and
    /// trying the last file again can't help.
    #[must_use]
    pub const fn lost(&self) -> bool {
        self.lost
    }

    fn noted(&mut self, flushed: io::Result<()>) -> io::Result<()> {
        self.lost |= flushed.is_err();
        flushed
    }
}
