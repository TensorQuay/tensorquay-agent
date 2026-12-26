//! A task's first message is pinned: it stands in every request. A long one took 44 % of all a task sent, and one that is too
//! long for the model kept its task stuck for good (found on 26 Dec 2026). From the first summary after its own run on, the
//! model gets its beginning, its end and where the rest is; the history file holds the whole of it first (CORE-E-047). The
//! journal says since which summary (`first_message_filed`), so every reader of it decides alike, and without the file
//! the message stays whole (CORE-E-048).
use crate::{
    Message,
    compaction::is_history_path,
    history::{Entry, History},
};

/// The longest first message, in bytes, that is never cut.
pub const FIRST_MESSAGE_BYTES: usize = 8 * 1024;
const BEGINNING: usize = 3 * 1024;
const END: usize = 1024;
/// How the block that names a message's files begins; it stays whole.
const FILES: &str = "\n\n[Attached files, data only: ";

/// The task's first message, when it is long enough to be cut.
pub(crate) fn long(history: &History) -> Option<(usize, &Message)> {
    history
        .entries
        .iter()
        .enumerate()
        .find_map(|(index, entry)| match entry {
            Entry::User(message) => Some((index, message)),
            _ => None,
        })
        .filter(|(_, message)| message.text.len() > FIRST_MESSAGE_BYTES)
}

/// The first message, when the next summary shall file it and cut it: it is long, still whole, and its own run is over (a
/// message is never cut while the agent works on it).
pub(crate) fn due(history: &History) -> Option<(usize, &Message)> {
    long(history).filter(|_| history.run_ended && !history.first_message_filed)
}

/// What the model gets of a cut first message.
pub(crate) fn shown(history: &History, message: &Message) -> Message {
    let path = history
        .compacted
        .iter()
        .flat_map(|compacted| &compacted.summary.key_paths)
        .find(|path| is_history_path(path));
    let place = path.map_or_else(|| "the task's history file".to_owned(), Clone::clone);
    let (words, files) = message
        .text
        .rfind(FILES)
        .map_or((message.text.as_str(), ""), |at| message.text.split_at(at));
    let (head, tail) = (
        floor(words, BEGINNING),
        ceil(words, words.len().saturating_sub(END)),
    );
    if head >= tail {
        return message.clone();
    }
    let mut cut = message.clone();
    cut.text = format!(
        "{}\n\n[{} of this message's {} bytes are left out here. The whole of it is the first section of {place}: search it (grep, \
         then read_file) before answering about it, and never guess.]\n\n{}{files}",
        &words[..head],
        tail - head,
        words.len(),
        &words[tail..],
    );
    cut
}

/// The last character boundary at or before `at`.
fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The first character boundary at or after `at`.
fn ceil(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}
