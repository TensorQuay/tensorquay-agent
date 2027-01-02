//! What was shown with an earlier message (CORE-U-122). Its pictures and sounds go to the model with that message's run alone;
//! a later request has their paths. A model that reads only those takes its own true answer back, so the message says that they
//! were shown, and only where the journal proves it: no line is better than a wrong one.
use super::{Entry, History};
use std::collections::BTreeSet;
use tqa_types::Seq;

/// Said of files that can't be told apart here: a count says how much went out, not which file did.
const SHOWN: &str = "\n[You were shown the pictures and sounds among these files with this message, as far as they could be \
                     sent. They are not sent again: use read_file to see or hear one again.]";

/// The endings of files that go out with a message: the pictures, and the sounds as far as they are sent under a name.
const ENDINGS: [&str; 17] = [
    "png", "jpg", "jpeg", "gif", "webp", "wav", "mp3", "m4a", "m4b", "ogg", "oga", "opus", "flac",
    "mpga", "weba", "mka", "aac",
];

/// The entries that were shown with their files, and whether the run so far has a result: what is counted from then on may be
/// what the agent read.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shown {
    entries: BTreeSet<usize>,
    result: bool,
}

impl Shown {
    pub(super) fn run_starts(&mut self) {
        self.result = false;
    }
    pub(super) fn has_result(&mut self) {
        self.result = true;
    }
}

impl History {
    /// A request of the active run carried pictures or sounds.
    pub(super) fn carried_media(&mut self) {
        if self.active.is_none() || self.shown.result {
            return;
        }
        let message = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::User(_)));
        if let Some(index) = message
            && self
                .attachments
                .get(&index)
                .is_some_and(|paths| paths.iter().any(|path| is_media(path)))
        {
            self.shown.entries.insert(index);
        }
    }

    /// What stands below the files of the message at `index`. Nothing below one that is kept beside a summary: a history cut
    /// there has it without its run, and must read as the whole one does.
    pub(crate) fn shown_line(&self, index: usize) -> Option<&'static str> {
        let through = self
            .compacted
            .as_ref()
            .map_or(Seq::ZERO, |compacted| compacted.through);
        (self.shown.entries.contains(&index) && self.starts[index].0 > through).then_some(SHOWN)
    }
}

fn is_media(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ending| ENDINGS.iter().any(|name| ending.eq_ignore_ascii_case(name)))
}
