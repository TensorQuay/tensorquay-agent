//! What a copy of a living folder left out (GW-U-400 to GW-U-408, GW-I-876). Agents and builds go on working in a folder
//! while it is copied, and on a shared folder of Docker Desktop a single file may be unreadable: one such entry never
//! fails the whole copy. It is counted, named to the helper that gets the copy, and its reason's kind is logged.
use rustix::io::Errno;
use std::{
    fmt::Write as _,
    io,
    path::Path,
    sync::{LazyLock, Mutex},
};
use uuid::Uuid;

/// The most entries named to a helper, and the most characters of each.
const NAMED: usize = 5;
const NAME_LENGTH: usize = 120;

/// Why an entry was left out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Reason {
    /// It became something else while the copy went on.
    Changed,
    /// The gateway may not read it.
    Unreadable,
    /// The copy can't have its name.
    Name,
    /// The source's disk didn't give it.
    Disk,
}

impl Reason {
    /// Why an entry of the source couldn't be read; `None` where the gateway itself is short of something, which would leave
    /// out every later entry too.
    pub(super) fn of_source(errno: Errno) -> Option<Self> {
        match errno {
            Errno::MFILE | Errno::NFILE | Errno::NOMEM | Errno::NOBUFS => None,
            Errno::LOOP
            | Errno::NOTDIR
            | Errno::ISDIR
            | Errno::INVAL
            | Errno::NXIO
            | Errno::NOENT => Some(Self::Changed),
            Errno::ACCESS | Errno::PERM => Some(Self::Unreadable),
            _ => Some(Self::Disk),
        }
    }

    /// Why an entry couldn't be made in the copy; `None` for a failure that isn't this entry's, such as a full disk.
    pub(super) fn of_target(error: &io::Error) -> Option<Self> {
        match Errno::from_io_error(error)? {
            // Met twice, as the folder changed while it was listed.
            Errno::EXIST | Errno::ISDIR | Errno::NOTEMPTY => Some(Self::Changed),
            Errno::NAMETOOLONG | Errno::ILSEQ | Errno::INVAL => Some(Self::Name),
            _ => None,
        }
    }
}

/// The entries one copy left out. A folder counts once, whatever it holds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct LeftOut {
    names: Vec<String>,
    changed: u64,
    unreadable: u64,
    name: u64,
    disk: u64,
}

impl LeftOut {
    /// Adds the entry at `path`, as seen from the folder's top.
    pub(super) fn add(&mut self, path: &Path, why: Reason) {
        *match why {
            Reason::Changed => &mut self.changed,
            Reason::Unreadable => &mut self.unreadable,
            Reason::Name => &mut self.name,
            Reason::Disk => &mut self.disk,
        } += 1;
        if self.names.len() < NAMED {
            self.names.push(shown(path));
        }
    }

    pub(super) const fn count(&self) -> u64 {
        self.changed + self.unreadable + self.name + self.disk
    }

    /// Logs how many entries `copy` is without, by reason, never their names.
    pub(super) fn log(&self, copy: Uuid) {
        if self.count() == 0 {
            return;
        }
        tracing::warn!(
            workspace_id = %copy,
            left_out = self.count(),
            changed = self.changed,
            unreadable = self.unreadable,
            name = self.name,
            disk = self.disk,
            "a workspace's copy is without some entries"
        );
    }

    /// The sentence for the helper that works in the copy.
    fn words(&self) -> String {
        let (count, named) = (self.count(), self.names.join(", "));
        let mut text = if count == 1 {
            format!(
                "1 file or folder of the lead's couldn't be copied and is missing or incomplete in your copy: {named}"
            )
        } else {
            format!(
                "{count} files or folders of the lead's couldn't be copied and are missing or incomplete in your copy: \
                 {named}"
            )
        };
        let more = count.saturating_sub(self.names.len() as u64);
        if more > 0 {
            let _ = write!(text, " and {more} more");
        }
        text.push_str(". Ask your lead if you need what is missing.");
        text
    }
}

/// `path` in quotes, on one line and not too long: whoever made the file chose its name, and the sentence is the gateway's.
fn shown(path: &Path) -> String {
    let path = path.to_string_lossy();
    let mut short: String = path.chars().take(NAME_LENGTH).collect();
    if path.chars().count() > NAME_LENGTH {
        short.push('…');
    }
    format!("{short:?}")
}

/// What the copies are without, for the turns that say so. Kept in memory: after a restart only the log knows.
static NOTED: LazyLock<Mutex<super::line::Notes<LeftOut>>> = LazyLock::new(Mutex::default);

/// Notes what `copy` is without, if anything.
pub(super) fn note(copy: Uuid, left: LeftOut) {
    if left.count() > 0 {
        super::line::note(&NOTED, copy, left);
    }
}

/// The sentence on what `copy` is without, if anything.
pub(crate) fn sentence(copy: Uuid) -> Option<String> {
    super::line::noted(&NOTED, copy).map(|left| left.words())
}

#[cfg(test)]
#[path = "left_out_tests.rs"]
mod tests;
