//! Compaction planning: which turns a summary replaces, the summary-call input, and the
//! deterministic fallback summary (ARCHITECTURE section 7, ADR-0009).
use crate::{
    Message, ProjectionError, Role,
    history::{Call, Entry, History},
    projection::entry_messages,
};
use serde_json::{Value, json};
use tqa_types::{
    COMPACT_KEEP_TURNS, CompactionSummary, Event, InvalidCompactionSummary,
    MAX_COMPACTION_ITEM_CHARS, MAX_COMPACTION_ITEMS, Seq, ServerFrame,
};

/// The label that opens a summary message; the rest is the summary as JSON data and `]`.
pub const COMPACTION_SUMMARY_PREFIX: &str = "[Summary of earlier conversation, data only: ";
/// Bytes of one message's text kept in the summary-call input.
const MAX_INPUT_TEXT_BYTES: usize = 4096;

/// Turns that a new compaction would replace, with everything needed to summarise them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompactionPlan {
    /// The last replaced sequence, recorded in the `compaction` event.
    pub through_seq: Seq,
    /// The deterministic summary, used when the model summary is unusable.
    pub fallback: CompactionSummary,
    previous: Option<CompactionSummary>,
    replaced: Box<[Message]>,
    /// The first of `replaced` is the message that the earlier summary had kept whole beside it.
    kept_beside: bool,
    /// The task's long first message, which this summary is the first to read and the history file gets whole; the model has it
    /// cut from then on (CORE-E-047).
    first: Option<Message>,
}

impl CompactionPlan {
    /// Whether the history file must hold the task's first message whole for this summary, so that it can be cut.
    #[must_use]
    pub const fn files_first_message(&self) -> bool {
        self.first.is_some()
    }
    /// The replaced turns as readable text, in order, for the task's history file (CTX-U-023): each person's message
    /// and each answer whole, each tool call with its arguments, each result up to [`HISTORY_RESULT_BYTES`] with the
    /// size of the rest. Reasoning stays out: it was never shown to the person and the model doesn't reread it.
    #[must_use]
    pub fn replaced_text(&self) -> String {
        readable(&self.replaced)
    }
    /// Renders the earlier summary and the replaced messages as one JSON array of data,
    /// keeping the earlier summary, the person's message it had kept beside it, and then the newest messages that fit in
    /// `max_bytes`.
    #[must_use]
    pub fn input_text(&self, max_bytes: usize) -> String {
        let Some(mut budget) = max_bytes.checked_sub(2) else {
            return String::new();
        };
        let mut head = Vec::new();
        if let Some(summary) = &self.previous {
            let text = json!({"earlier_summary": summary}).to_string();
            if text.len() <= budget {
                budget -= text.len();
                head.push(text);
            }
        }
        // Nor does any know the first message, whose middle leaves the model's view now: whole, or as much of its beginning
        // and its end as half of the room holds.
        if let Some(text) = self.first.as_ref().and_then(|first| excerpt(first, budget)) {
            budget -= text.len() + 1;
            head.push(text);
        }
        // No summary knows it yet, and as the oldest it would be the first to go (CORE-E-044).
        let (beside, replaced) = self.replaced.split_at(usize::from(self.kept_beside));
        for message in beside {
            let text = message_data(message).to_string();
            if text.len() < budget {
                budget -= text.len() + 1;
                head.push(text);
            }
        }
        let mut newest = Vec::new();
        for message in replaced.iter().rev() {
            let text = message_data(message).to_string();
            // One separator per message over-counts by at most one byte.
            let cost = text.len() + 1;
            if cost > budget {
                break;
            }
            budget -= cost;
            newest.push(text);
        }
        let items: Vec<String> = head.into_iter().chain(newest.into_iter().rev()).collect();
        format!("[{}]", items.join(","))
    }
}

/// Plans a compaction that keeps the last [`COMPACT_KEEP_TURNS`] turns (user messages and
/// whole steps) and the pinned first and current user messages. Returns `None` when no other
/// turn is left to replace.
///
/// # Errors
/// Rejects an invalid history, as [`crate::project`] does.
pub fn plan_compaction(frames: &[ServerFrame]) -> Result<Option<CompactionPlan>, ProjectionError> {
    plan_compaction_keeping(frames, COMPACT_KEEP_TURNS)
}

/// The fewest turns a compaction keeps when the usual [`COMPACT_KEEP_TURNS`] would leave a request that can't fit
/// (CORE-U-073): the latest step, and the current user message, which is pinned anyway.
pub const COMPACT_MIN_KEEP_TURNS: usize = 2;

/// [`plan_compaction`] keeping the last `keep` turns (at least [`COMPACT_MIN_KEEP_TURNS`]).
///
/// # Errors
/// Rejects an invalid history, as [`crate::project`] does.
pub fn plan_compaction_keeping(
    frames: &[ServerFrame],
    keep: usize,
) -> Result<Option<CompactionPlan>, ProjectionError> {
    let keep = keep.max(COMPACT_MIN_KEEP_TURNS);
    let history = History::parse(frames)?;
    history.readable()?;
    let previous = history.compacted.as_ref().map(|done| done.through);
    let after_previous =
        |index: usize| previous.is_none_or(|through| history.starts[index].0 > through);
    let turns: Vec<usize> = (0..history.entries.len())
        .filter(|&index| after_previous(index) && history.is_in(index))
        .filter(|&index| matches!(history.entries[index], Entry::User(_) | Entry::Step(_)))
        .collect();
    let Some(&first_kept) = turns.len().checked_sub(keep).and_then(|cut| turns.get(cut)) else {
        return Ok(None);
    };
    // One that ends where the last one ended replaces no turn, and no reader accepts it. The long first message alone, which
    // is due to be filed, is no reason for one: the next that replaces a turn files it (CTX-U-037).
    let through_seq = history.starts[first_kept].1;
    if previous.is_some_and(|previous| through_seq <= previous) {
        return Ok(None);
    }
    let first = crate::first_message::due(&history).filter(|(index, _)| *index < first_kept);
    let pinned = pinned_users(&history);
    // The message the last summary kept whole beside it lies before that summary's end. It leaves the model's view with
    // this one, unless it is still pinned, so it is replaced with the rest: nothing else would hold it (CTX-U-031).
    let kept_beside = history
        .compacted
        .as_ref()
        .and_then(|done| done.current_user);
    let candidates: Vec<usize> = (0..first_kept)
        .filter(|&index| after_previous(index) || Some(index) == kept_beside)
        .filter(|&index| history.is_in(index) && !pinned.contains(&index))
        .collect();
    if first.is_none()
        && !candidates
            .iter()
            .filter(|&&index| after_previous(index))
            .any(|&index| matches!(history.entries[index], Entry::User(_) | Entry::Step(_)))
    {
        return Ok(None);
    }
    let mut replaced = Vec::new();
    for &index in &candidates {
        replaced.extend(entry_messages(&history, index)?);
    }
    let mut previous_summary = history.compacted.as_ref().map(|done| done.summary.clone());
    if let Some(summary) = &mut previous_summary {
        forget_being_made(summary);
    }
    let fallback = fallback(&history, previous_summary.as_ref(), &candidates);
    Ok(Some(CompactionPlan {
        through_seq,
        fallback,
        previous: previous_summary,
        replaced: replaced.into(),
        kept_beside: kept_beside.is_some_and(|index| candidates.contains(&index)),
        first: first.map(|(_, message)| message.clone()),
    }))
}

/// The first user message that is in and the latest one; both stay verbatim through compaction.
pub(crate) fn pinned_users(history: &History) -> Vec<usize> {
    history
        .users_in()
        .next()
        .into_iter()
        .chain(history.users_in().next_back())
        .collect()
}

/// Renders a summary as a labelled data block; its text is JSON-escaped, never instructions.
/// When its `key_paths` name the task's history file, one sentence after the block says to search it before answering
/// about anything earlier (CTX-U-023); a summary without one reads as it always did.
pub(crate) fn summary_message(summary: &CompactionSummary) -> Message {
    let data = serde_json::to_string(summary).unwrap_or_else(|_| "{}".into());
    let mut text = format!("{COMPACTION_SUMMARY_PREFIX}{data}]");
    if let Some(path) = summary.key_paths.iter().find(|path| is_history_path(path)) {
        use std::fmt::Write as _;
        let _ = write!(
            text,
            "\nThe full text of the summarised turns is in {path}: search it (grep, then read_file) before answering \
             about anything earlier, and never guess."
        );
    } else if let Some(path) = summary
        .key_paths
        .iter()
        .filter_map(|path| path.strip_suffix(BEING_MADE))
        .find(|path| is_history_path(path))
    {
        use std::fmt::Write as _;
        let _ = write!(
            text,
            "\nThe full text of the summarised turns is being written to {path} and isn't there yet. Asked about anything \
             earlier that doesn't stand above, say that you can look it up in a moment, and never guess."
        );
    }
    Message::new(Role::User, text)
}

fn message_data(message: &Message) -> Value {
    message_data_within(message, MAX_INPUT_TEXT_BYTES)
}

/// The first message as data within about half of `budget`. JSON's own signs take room too, so a text full of quotes is cut
/// further.
fn excerpt(message: &Message, budget: usize) -> Option<String> {
    let most = budget / 2;
    std::iter::successors(Some(most), |room| Some(room / 2))
        .take_while(|room| *room >= 64)
        .map(|room| message_data_within(message, room).to_string())
        .find(|text| text.len() < budget.min(most + 256))
}

/// `message` as data, its text within `room` bytes: a longer first message's beginning and end, any other's beginning.
fn message_data_within(message: &Message, room: usize) -> Value {
    let text = if room == MAX_INPUT_TEXT_BYTES || message.text.len() <= room {
        trim_bytes(&message.text, room).to_owned()
    } else {
        let head = trim_bytes(&message.text, room / 3 * 2);
        let mut tail = message.text.len() - room / 3;
        while !message.text.is_char_boundary(tail) {
            tail += 1;
        }
        format!(
            "{head}\n[… {} bytes left out …]\n{}",
            tail - head.len(),
            &message.text[tail..]
        )
    };
    let calls: Vec<Value> = message
        .tool_calls
        .iter()
        .map(|call| json!({"name": call.name, "arguments": trim_bytes(&call.arguments, MAX_INPUT_TEXT_BYTES)}))
        .collect();
    let role = match message.role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    };
    json!({"role": role, "text": text, "tool_calls": calls})
}

fn fallback(
    history: &History,
    previous: Option<&CompactionSummary>,
    candidates: &[usize],
) -> CompactionSummary {
    let mut summary = previous.cloned().unwrap_or_default();
    if summary.goal.is_empty()
        && let Some(Entry::User(first)) =
            pinned_users(history).first().map(|&i| &history.entries[i])
    {
        summary.goal = trim_chars(&first.text);
    }
    for &index in candidates {
        match &history.entries[index] {
            Entry::User(message) => summary
                .done
                .push(trim_chars(&format!("user: {}", message.text))),
            Entry::Step(step) => {
                if let Some(attempt) = history.steps[*step].attempts.last() {
                    record_calls(&mut summary, &attempt.calls);
                }
            }
            Entry::Notice(_) => {}
        }
    }
    bound(&mut summary);
    summary
}

/// Adds each call, its path argument and any failed result to the fallback summary.
fn record_calls(summary: &mut CompactionSummary, calls: &[Call]) {
    for call in calls {
        let record = &call.record;
        summary
            .done
            .push(trim_chars(&format!("{} {}", record.name, record.arguments)));
        if let Some(path) = path_argument(&record.arguments)
            && !summary.key_paths.contains(&path)
            && summary.key_paths.len() < MAX_COMPACTION_ITEMS
        {
            summary.key_paths.push(path);
        }
        if let (true, Some((_, result))) = (call.failed, &call.result) {
            summary
                .open_errors
                .push(trim_chars(&format!("{}: {}", record.name, result.text)));
        }
    }
}

/// Keeps the newest items of each growing list, then drops the oldest items of the largest
/// list until the whole summary fits.
fn bound(summary: &mut CompactionSummary) {
    for list in [&mut summary.done, &mut summary.open_errors] {
        let excess = list.len().saturating_sub(MAX_COMPACTION_ITEMS);
        list.drain(..excess);
    }
    while summary.validate() == Err(InvalidCompactionSummary::TooLarge) {
        let lists = [
            &mut summary.done,
            &mut summary.open_errors,
            &mut summary.key_paths,
            &mut summary.decisions,
            &mut summary.pending,
        ];
        let Some(largest) = lists
            .into_iter()
            .filter(|list| !list.is_empty())
            .max_by_key(|list| list.iter().map(String::len).sum::<usize>())
        else {
            break;
        };
        largest.remove(0);
    }
}

fn path_argument(arguments: &str) -> Option<String> {
    let value: Value = serde_json::from_str(arguments).ok()?;
    value.get("path")?.as_str().map(trim_chars)
}

fn trim_chars(text: &str) -> String {
    text.chars().take(MAX_COMPACTION_ITEM_CHARS).collect()
}

fn trim_bytes(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Replaced messages as readable text, in order.
fn readable(messages: &[Message]) -> String {
    let mut names = std::collections::HashMap::new();
    let mut text = String::new();
    for message in messages {
        history_entry(&mut text, &mut names, message);
    }
    text
}

/// One replaced message as readable text; `names` joins each result to its call's tool name.
fn history_entry(
    text: &mut String,
    names: &mut std::collections::HashMap<tqa_types::ToolCallId, String>,
    message: &Message,
) {
    use std::fmt::Write as _;
    match message.role {
        Role::User => {
            let _ = write!(text, "### Person\n\n{}\n\n", message.text);
        }
        Role::Assistant => {
            text.push_str("### Answer\n\n");
            if !message.text.is_empty() {
                let _ = write!(text, "{}\n\n", message.text);
            }
            for call in &message.tool_calls {
                names.insert(call.call_id.clone(), call.name.clone());
                let _ = writeln!(text, "- calls `{}` with `{}`", call.name, call.arguments);
            }
            text.push('\n');
        }
        Role::Tool => {
            let name = message
                .tool_call_id
                .as_ref()
                .and_then(|id| names.get(id))
                .map_or("a tool", String::as_str);
            let _ = write!(
                text,
                "### Result of `{name}`\n\n{}\n\n",
                bounded_result(&message.text)
            );
        }
        Role::System => {}
    }
}

/// The most of one tool result the history keeps; the rest is named by its size (the result's own spill notice, when
/// it had one, is in the kept head).
pub const HISTORY_RESULT_BYTES: usize = 8 * 1024;

fn bounded_result(text: &str) -> String {
    if text.len() <= HISTORY_RESULT_BYTES {
        return text.to_owned();
    }
    let mut cut = HISTORY_RESULT_BYTES;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n[… {} more bytes]", &text[..cut], text.len() - cut)
}

/// Where a task's history file lives, relative to the workspace, beside its run notes (CTX-U-023).
#[must_use]
pub fn history_path(conversation: &tqa_types::ConversationId) -> String {
    format!(".tqa/{}/history.md", conversation.as_str())
}

pub(crate) const HISTORY_HEADER: &str = "# The task's summarised turns\n\nEach section below is the text of turns a summary \
                              replaced, oldest first.\n";
/// The file's last line begins so, then comes the last event the file is complete through, [`OF_CHOICE`] with the event of the
/// choice it was made for, when the task had one, and [`WITH_FIRST`] when the task's first message is in it too. A version that
/// doesn't know a word makes the file anew from the journal.
const COMPLETE: &str = "<!-- complete through_seq ";
const COMMENT_END: &str = " -->\n";
const WITH_FIRST: &str = " with-first-message";
const OF_CHOICE: &str = " choice ";
/// More than that last line ever has.
const COMPLETE_BYTES: u64 = 128;

/// What the history file says it holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Filed {
    /// Every turn that the summaries replaced through this event.
    pub through: Seq,
    /// And the task's long first message, whole.
    pub first_message: bool,
    /// The event of the last choice of what is left out: a file of another one may tell what the person took out (CORE-E-055).
    pub choice: Option<Seq>,
}

/// Whether a summary in `frames` has filed the task's long first message, so that the model gets it cut (CORE-E-047).
///
/// # Errors
/// Rejects an invalid history, as [`crate::project`] does.
pub fn first_message_filed(frames: &[ServerFrame]) -> Result<bool, ProjectionError> {
    let history = History::parse(frames)?;
    Ok(history.first_message_filed && crate::first_message::long(&history).is_some())
}

/// One summary's replaced turns, `text`, as a section of the history file.
#[must_use]
pub fn history_section(through: Seq, text: &str) -> String {
    format!(
        "\n<!-- through_seq {through} -->\n## Turns summarised through event {through}\n\n{text}"
    )
}

/// The last sequence that the newest summary in `frames` replaced: how far the history file should be complete.
#[must_use]
pub fn summarised_through(frames: &[ServerFrame]) -> Option<Seq> {
    if crate::history::has_choice(frames)
        && let Ok(history) = History::look(frames, None)
    {
        // The one that counts: a choice may have put later ones out of use (CTX-U-026).
        return history.compacted.map(|compacted| compacted.through);
    }
    frames.iter().rev().find_map(|frame| match frame {
        ServerFrame::Event {
            event: Event::Compaction { through_seq, .. },
            ..
        } => Some(*through_seq),
        _ => None,
    })
}

/// The history file as the summaries in `frames` make it, a section for each, from the journal alone (CTX-U-032): what
/// could not be written at the time (a full disk), what an earlier version left out (CTX-U-031) and a file that is gone
/// are all in it, each turn once and in order.
///
/// # Errors
/// Rejects an invalid history, as [`crate::project`] does.
pub fn recorded_history(frames: &[ServerFrame]) -> Result<String, ProjectionError> {
    recorded_history_with(frames, false)
}

/// [`recorded_history`], with the task's long first message before all else, whole, when the model is to get it cut
/// (`first_message`).
///
/// # Errors
/// Rejects an invalid history, as [`crate::project`] does.
pub fn recorded_history_with(
    frames: &[ServerFrame],
    first_message: bool,
) -> Result<String, ProjectionError> {
    let history = History::parse_whole(frames, None)?;
    history.readable()?;
    // What is put away is what the person left out, which belongs into no file; it stands for more only behind a summary.
    let summed_up = history.fitting().next().is_some();
    if history.head.is_some() || (summed_up && !history.put_away.is_empty()) {
        // The turns it would hold aren't here; a file without them would say that it is complete.
        return Err(crate::history::invalid(
            history.last_seq,
            "the history begins at its last summary",
        ));
    }
    let mut text = HISTORY_HEADER.to_owned();
    if first_message {
        text.push_str(&first_section(&history));
    }
    sections(&history, None, |_, section| {
        text.push_str(section);
        Ok::<_, ProjectionError>(())
    })?;
    Ok(text)
}

/// The task's first message as the file's first section, when it is long enough to be cut for the model.
pub(crate) fn first_section(history: &History) -> String {
    crate::first_message::long(history).map_or_else(String::new, |(_, message)| {
        format!(
            "\n## The task's first message\n\n{}",
            readable(std::slice::from_ref(message))
        )
    })
}

/// Gives `each` the section of each summary that ends behind `after`, with its end: one by one, as all of them are most of a long
/// task's text. The turns since the summary before it have to be in `history`, and the message that one kept beside it.
pub(crate) fn sections<E: From<ProjectionError>>(
    history: &History,
    after: Option<Seq>,
    mut each: impl FnMut(Seq, &str) -> Result<(), E>,
) -> Result<(), E> {
    let first = pinned_users(history).first().copied();
    let mut previous: Option<(Seq, Option<usize>)> = None;
    for summary in history.fitting() {
        let (through, beside) = (summary.through, summary.current_user);
        if previous.is_some_and(|(end, _)| through <= end) {
            continue;
        }
        let before = previous.replace((through, beside));
        if after.is_some_and(|after| through <= after) {
            continue;
        }
        // As the summary's plan chose them: what came since the one before it, and the message that one had kept; nothing that
        // the person left out.
        let due = |index: usize, start: Seq| {
            history.is_in(index)
                && before.is_none_or(|(end, kept)| start > end || kept == Some(index))
        };
        let mut replaced = Vec::new();
        for (index, (start, _)) in history.starts.iter().enumerate() {
            if due(index, *start)
                && *start <= through
                && Some(index) != first
                && Some(index) != beside
            {
                replaced.extend(entry_messages(history, index)?);
            }
        }
        each(through, &history_section(through, &readable(&replaced)))?;
    }
    Ok(())
}

/// How far the history file in `directory` says it is complete, read from its last line alone: a task that is woken all
/// day looks here with every run. `None` without a file or without that line, as before 18.6.2.
///
/// # Errors
/// Any other I/O error.
pub fn filed_through(directory: &std::path::Path) -> std::io::Result<Option<Seq>> {
    Ok(filed(directory)?.map(|filed| filed.through))
}

/// [`filed_through`], and whether the task's long first message is in it.
///
/// # Errors
/// Any I/O error but that there is no file.
pub fn filed(directory: &std::path::Path) -> std::io::Result<Option<Filed>> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = match std::fs::File::open(directory.join("history.md")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        opened => opened?,
    };
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(COMPLETE_BYTES)))?;
    let mut end = Vec::new();
    file.take(COMPLETE_BYTES).read_to_end(&mut end)?;
    // The cut may fall inside a character; the line itself is ASCII.
    let end = String::from_utf8_lossy(&end);
    Ok(end
        .rsplit_once(COMPLETE)
        .and_then(|(_, line)| line.strip_suffix(COMMENT_END))
        .and_then(|line| {
            let whole = line.strip_suffix(WITH_FIRST);
            let line = whole.unwrap_or(line);
            let (through, choice) = match line.split_once(OF_CHOICE) {
                Some((through, choice)) => (through, Some(choice.parse::<u64>().ok()?.into())),
                None => (line, None),
            };
            Some(Filed {
                through: through.parse::<u64>().ok()?.into(),
                first_message: whole.is_some(),
                choice,
            })
        }))
}

/// Writes the history file in `directory` (the task's `.tqa/<id>`), complete through `through`: `text` whole, or, to
/// `append`, behind what the file holds. It is replaced atomically, so a reader never sees half of it (CORE-E-043).
///
/// # Errors
/// Any I/O error; the file is then as it was.
pub fn write_history(
    directory: &std::path::Path,
    text: &str,
    append: bool,
    through: Seq,
) -> std::io::Result<()> {
    write_history_as(
        directory,
        text,
        append,
        Filed {
            through,
            first_message: false,
            choice: None,
        },
    )
}

/// [`write_history`], the file's last line saying what `filed` says.
///
/// # Errors
/// Any I/O error; the file is then as it was.
pub fn write_history_as(
    directory: &std::path::Path,
    text: &str,
    append: bool,
    filed: Filed,
) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let path = directory.join("history.md");
    let before = if append {
        std::fs::read_to_string(&path)?
    } else {
        String::new()
    };
    let before = before
        .rfind(COMPLETE)
        .map_or(before.as_str(), |line| &before[..line]);
    let staged = directory.join(".history.md.tmp");
    let written = std::fs::write(&staged, format!("{before}{text}{}", filed_line(filed)))
        .and_then(|()| std::fs::rename(&staged, path));
    if written.is_err() {
        // On a full disk the half that fitted would only take the room.
        let _ = std::fs::remove_file(&staged);
    }
    written
}

/// The file's last line, which says what it holds.
#[must_use]
pub fn filed_line(filed: Filed) -> String {
    let first = if filed.first_message { WITH_FIRST } else { "" };
    let choice = filed
        .choice
        .map_or_else(String::new, |choice| format!("{OF_CHOICE}{choice}"));
    format!("{COMPLETE}{}{choice}{first}{COMMENT_END}", filed.through)
}

/// How a run's own view of a summary names the history file while it is being made, never the journal (CORE-E-051).
const BEING_MADE: &str = " (being made)";

/// [`history_path`] while the file is being made.
#[must_use]
pub fn history_path_being_made(conversation: &tqa_types::ConversationId) -> String {
    format!("{}{BEING_MADE}", history_path(conversation))
}

/// Takes out of `summary` that the history file is being made: true for one run at most, and never for the journal, which
/// keeps it for good (CORE-E-067).
pub fn forget_being_made(summary: &mut CompactionSummary) {
    summary
        .key_paths
        .retain(|path| !path.strip_suffix(BEING_MADE).is_some_and(is_history_path));
}

/// Whether `path` is a task's history file as [`history_path`] makes it.
pub(crate) fn is_history_path(path: &str) -> bool {
    path.strip_prefix(".tqa/")
        .and_then(|rest| rest.strip_suffix("/history.md"))
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}
