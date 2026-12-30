//! A task's first message is pinned: it stands in every request. A long one took 44 % of all a task sent, and one that is too
//! long for the model kept its task stuck for good (found on 26 Dec 2026). From the first summary after its own run on, the
//! model gets its beginning, its end and where the rest is; the history file holds the whole of it first (CORE-E-047). The
//! journal says since which summary (`first_message_filed`), so every reader of it decides alike, and without the file
//! the message stays whole (CORE-E-048). A file can go later, as the person goes back: until it is there again a run's own view
//! says that nothing is filed (CORE-E-071).
use crate::{
    Message,
    compaction::is_history_path,
    history::{Entry, History},
};
use tqa_types::{Event, Seq, ServerFrame};

/// The longest first message, in bytes, that is never cut.
pub const FIRST_MESSAGE_BYTES: usize = 8 * 1024;
const BEGINNING: usize = 3 * 1024;
const END: usize = 1024;
/// How the block that names a message's files begins; it stays whole.
const FILES: &str = "\n\n[Attached files, data only: ";

/// The task's first message, when it is long enough to be cut.
pub(crate) fn long(history: &History) -> Option<(usize, &Message)> {
    history
        .users_in()
        .next()
        .and_then(|index| match &history.entries[index] {
            Entry::User(message) => Some((index, message)),
            _ => None,
        })
        .filter(|(_, message)| message.text.len() > FIRST_MESSAGE_BYTES)
}

/// The first message, when the next summary shall file it and cut it: it is long, still whole, and its own run is over (a
/// message is never cut while the agent works on it).
pub(crate) fn due(history: &History) -> Option<(usize, &Message)> {
    long(history).filter(|_| history.first_run_ended() && !history.first_message_filed)
}

/// What the model gets of a cut first message. Only a file that the summary names is named: until it is there nobody can read the
/// middle (CORE-E-071).
pub(crate) fn shown(history: &History, message: &Message) -> Message {
    let path = history
        .compacted
        .iter()
        .flat_map(|compacted| &compacted.summary.key_paths)
        .find(|path| is_history_path(path));
    let mut cut = message.clone();
    if let Some(text) = without_middle(&message.text, path.map(String::as_str)) {
        cut.text = text;
    }
    cut
}

/// Says in `frames` that no summary filed the first message, so that the model gets it whole; which events said it. Only for a
/// run's own view: [`first_message_filed_again`] takes it back.
pub fn first_message_not_filed(frames: &mut [ServerFrame]) -> Vec<Seq> {
    let mut said = Vec::new();
    each_filed(frames, &mut |seq, filed| {
        if std::mem::take(filed) {
            said.push(seq);
        }
    });
    said
}

/// Takes back what [`first_message_not_filed`] changed in the events `said`.
pub fn first_message_filed_again(frames: &mut [ServerFrame], said: &[Seq]) {
    each_filed(frames, &mut |seq, filed| *filed |= said.contains(&seq));
}

/// Every place where the journal, whole or cut, says whether the first message was filed, with its event.
fn each_filed(frames: &mut [ServerFrame], visit: &mut impl FnMut(Seq, &mut bool)) {
    let mut one = |frame: &mut ServerFrame| {
        if let ServerFrame::Event { seq, event, .. } = frame {
            match event {
                Event::Compaction {
                    first_message_filed,
                    ..
                } => visit(*seq, first_message_filed),
                Event::HistoryHead(head) => visit(*seq, &mut head.first_message_filed),
                _ => {}
            }
        }
    };
    for frame in frames {
        if let ServerFrame::Event {
            event: Event::PutAway(away),
            ..
        } = frame
        {
            for inside in &mut away.summaries {
                one(&mut inside.event);
            }
        } else {
            one(frame);
        }
    }
}

/// `text`'s beginning, a note that says what is left out and that `place` has the whole of it, or that it can't be read when
/// there is no such place, and its end with its list of files; `None` for one too short to leave anything out.
fn without_middle<'a>(text: &str, place: impl Into<Option<&'a str>>) -> Option<String> {
    // A list of files that stands in somebody else's block is part of their words, not the message's own (CTX-U-039).
    let (words, files) = text
        .rfind(FILES)
        .map(|at| text.split_at(at))
        .filter(|(words, files)| around(words, files).0.is_empty())
        .unwrap_or((text, ""));
    let (head, tail) = (
        floor(words, BEGINNING),
        ceil(words, words.len().saturating_sub(END)),
    );
    if head >= tail {
        return None;
    }
    let (closed, opened) = around(&words[..head], &words[tail..]);
    let rest = place.into().map_or_else(
        || " and can't be read just now. If an answer needs them, ask the person for them, and never guess.".to_owned(),
        |place| {
            format!(
                ". The whole of it is the first section of {place}: search it (grep, then read_file) before answering about \
                 it, and never guess."
            )
        },
    );
    Some(format!(
        "{}{closed}\n\n[{} of this message's {} bytes are left out here{rest}]\n\n{opened}{}{files}",
        &words[..head],
        tail - head,
        words.len(),
        &words[tail..],
    ))
}

/// The tags that end a block of somebody else's words before the note above and open it again after it, when the cut falls
/// inside one: in it, the note would be as little to follow as they are. The first that is open at the cut and ends after it
/// is the outermost: one that its words hold stands behind it.
fn around(head: &str, tail: &str) -> (String, String) {
    const OPENING: &str = "<untrusted-content source=\"";
    head.match_indices(OPENING)
        .filter(|(at, _)| *at == 0 || head.as_bytes().get(at - 1) == Some(&b'\n'))
        .find_map(|(at, _)| {
            let tag = head.get(at..)?.lines().next()?;
            let (_, id) = tag.strip_suffix("\">")?.rsplit_once(" id=\"")?;
            let end = format!("</untrusted-content id=\"{id}\">");
            let hex = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit());
            (hex && !head.contains(&end) && tail.contains(&end))
                .then(|| (format!("\n{end}"), format!("{tag}\n")))
        })
        .unwrap_or_default()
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

#[cfg(test)]
#[path = "first_message_tests.rs"]
mod tests;
