//! CORE-E-051: a task's history file that has to be made anew, when the memory no longer holds the task's beginning. It is made
//! from the stored journal, page by page: before the run's first step, or beside the run when the journal is long. The model is
//! told to search it only once it is there.
mod stored_journal;
mod support;
use std::{
    path::Path,
    sync::{Arc, atomic::Ordering},
};
use stored_journal::*;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_context::{
    Filed, filed, first_message_filed, from_summary, recorded_history_with, summarised_through,
    write_history_as,
};
use tqa_core::{HistoryFiler, RunOutcome, Runner, UserTurn};
use tqa_tools::ToolRegistry;
use tqa_types::{Event, ServerFrame};

/// The file as the whole journal makes it.
fn wanted(whole: &[ServerFrame]) -> Fallible<String> {
    let place = tempfile::tempdir()?;
    let first_message = first_message_filed(whole)?;
    let filed = Filed {
        through: summarised_through(whole).ok_or("no summary")?,
        first_message,
        choice: None,
    };
    let text = recorded_history_with(whole, first_message)?;
    write_history_as(place.path(), &text, false, filed)?;
    Ok(std::fs::read_to_string(place.path().join("history.md"))?)
}

/// What the memory keeps of `whole`.
fn cut(whole: &[ServerFrame]) -> Fallible<Vec<ServerFrame>> {
    Ok(from_summary(whole).ok_or("it wasn't cut")?)
}

fn put(workspace: &Path, text: &str) -> TestResult {
    let path = workspace.join(HISTORY);
    std::fs::create_dir_all(path.parent().ok_or("no folder")?)?;
    Ok(std::fs::write(path, text)?)
}

const LATER: u64 = 1_000_000;

// TEST: CORE-E-051
#[tokio::test]
async fn core_e_051_a_complete_file_is_left_alone() -> TestResult {
    let whole = journal(4, "request 1")?;
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
    put(place.path(), &wanted(&whole)?)?;
    let given = run(&cut(&whole)?, &filer, place.path()).await?;
    assert!(given.contains(SEARCH), "{given}");
    assert_eq!(stored.begun(), 0, "no page is asked for");
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&whole)?
    );
    Ok(())
}

// TEST: CORE-E-051
/// Gone, a few summaries behind, or an earlier version's without the long first message: the same file as from the whole.
#[tokio::test]
async fn core_e_051_it_is_made_from_the_stored_journal_before_the_first_step() -> TestResult {
    let long = format!("begins {} ends", "m".repeat(9 * 1024));
    for (what, first) in [
        ("gone", "request 1"),
        ("behind", "request 1"),
        ("no first message", &long),
    ] {
        let whole = journal(5, first)?;
        let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
        let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
        match what {
            "behind" => put(place.path(), &wanted(&whole[..150])?)?,
            "no first message" => {
                let text = recorded_history_with(&whole, false)?;
                let through = summarised_through(&whole).ok_or("no summary")?;
                let folder = place.path().join(".tqa/conversation");
                write_history_as(
                    &folder,
                    &text,
                    false,
                    Filed {
                        through,
                        first_message: false,
                        choice: None,
                    },
                )?;
            }
            _ => {}
        }
        let given = run(&cut(&whole)?, &filer, place.path()).await?;
        let made = std::fs::read_to_string(place.path().join(HISTORY)).unwrap_or_default();
        assert!(made == wanted(&whole)?, "{what}: {} bytes", made.len());
        assert!(given.contains(SEARCH), "{what}: {given}");
        assert_eq!(stored.begun(), 1, "{what}");
    }
    Ok(())
}

// TEST: CORE-E-051
/// A long journal: the run doesn't wait. It says that the file isn't there yet, a second run makes no second one, and the first
/// run after it is there sends the model to it.
#[tokio::test]
async fn core_e_051_a_long_one_is_made_beside_the_run() -> TestResult {
    let whole = journal(5, "request 1")?;
    let (stored, place) = (Stored::new(whole.clone(), 2), tempfile::tempdir()?);
    let filer = HistoryFiler::new(stored.clone(), 100, CancellationToken::new());
    let memory = cut(&whole)?;
    for number in 1..=2 {
        let given = run(&memory, &filer, place.path()).await?;
        assert!(
            given.contains(NOT_YET) && given.contains(HISTORY),
            "run {number}: {given}"
        );
        assert!(!given.contains(SEARCH), "run {number}: {given}");
        assert!(
            filed(&place.path().join(".tqa/conversation"))?.is_none(),
            "run {number}"
        );
    }
    stored.gate.add_permits(OPEN);
    filer.settled().await;
    assert_eq!(stored.begun(), 1, "made once");
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&whole)?
    );
    let given = run(&memory, &filer, place.path()).await?;
    assert!(
        given.contains(SEARCH) && !given.contains(NOT_YET),
        "{given}"
    );
    Ok(())
}

// TEST: CORE-E-051
/// The gateway doesn't answer, or hasn't stored the last summary yet: the run goes on without the file's name, and a later one
/// has it.
#[tokio::test]
async fn core_e_051_a_journal_that_cannot_be_read_costs_only_the_name() -> TestResult {
    let whole = journal(4, "request 1")?;
    let memory = cut(&whole)?;
    let place = tempfile::tempdir()?;
    let closed = Stored::new(whole.clone(), OPEN);
    closed.gate.close();
    let short = Stored::new(whole[..150].to_vec(), OPEN);
    for (what, stored) in [("no answer", closed), ("behind", short)] {
        let filer = HistoryFiler::new(stored, LATER, CancellationToken::new());
        let given = run(&memory, &filer, place.path()).await?;
        assert!(!given.contains(HISTORY), "{what}: {given}");
    }
    let filer = HistoryFiler::new(
        Stored::new(whole.clone(), OPEN),
        LATER,
        CancellationToken::new(),
    );
    let given = run(&memory, &filer, place.path()).await?;
    assert!(given.contains(SEARCH), "{given}");
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&whole)?
    );
    Ok(())
}

// TEST: CORE-E-051
/// Control: a short task whose memory holds all of it makes the file from there, as before.
#[tokio::test]
async fn core_e_051_a_whole_memory_asks_for_no_page() -> TestResult {
    let whole = journal(4, "request 1")?;
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
    let given = run(&whole, &filer, place.path()).await?;
    assert!(given.contains(SEARCH), "{given}");
    assert_eq!(stored.begun(), 0);
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&whole)?
    );
    Ok(())
}

/// A run whose message needs a summary first, on `memory` of `whole`; the task's journal after it.
async fn summed_up(
    (memory, whole): (&[ServerFrame], &[ServerFrame]),
    filer: &Arc<HistoryFiler>,
    workspace: &Path,
) -> Fallible<Vec<ServerFrame>> {
    // An answer is no summary, so the runtime's own stands in.
    let mut h = Harness::new(vec![answer(), answer()], ToolRegistry::new())?;
    h.deps.route.context_window = Some(12_288);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(whole));
    h.deps.filer = Some(filer.clone());
    h.deps.spill_dir = workspace.join(".tqa/conversation/spill");
    let sink = h.sink.clone();
    let turn = UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: "n".repeat(18_000),
        attachments: vec![],
    };
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let outcome = Runner::new(h.deps)?
        .run(memory, Some(turn), cancel, shutdown)
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let after = history(sink.events())?;
    assert!(
        summarised_through(&after) > summarised_through(whole),
        "control: a new summary"
    );
    Ok(after)
}

/// Whether the journal's last summary names the file.
fn named(journal: &[ServerFrame]) -> bool {
    journal
        .iter()
        .rev()
        .find_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::Compaction { summary, .. },
                ..
            } => Some(summary.key_paths.iter().any(|path| path == HISTORY)),
            _ => None,
        })
        .unwrap_or_default()
}

// TEST: CORE-E-051
/// The run itself makes the next summary while the file is gone: its section goes behind those from the stored journal. Where
/// the file is still being made, the journal's summary doesn't name it.
#[tokio::test]
async fn core_e_051_a_summary_in_the_run_goes_behind_what_was_stored() -> TestResult {
    let whole = journal(4, "request 1")?;
    let memory = cut(&whole)?;
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
    let after = summed_up((&memory, &whole), &filer, place.path()).await?;
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&after)?
    );
    assert!(named(&after));

    let (stored, place) = (Stored::new(whole.clone(), 1), tempfile::tempdir()?);
    let filer = HistoryFiler::new(stored.clone(), 100, CancellationToken::new());
    let after = summed_up((&memory, &whole), &filer, place.path()).await?;
    assert!(!named(&after), "it isn't there yet");
    // Then the gateway has the run's events too.
    (*stored.frames.lock().map_err(|_| "lock")?).clone_from(&after);
    stored.gate.add_permits(OPEN);
    filer.settled().await;
    assert_eq!(stored.begun(), 1);
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&after)?
    );
    Ok(())
}

// TEST: CORE-E-051
/// The gateway is away at the run's start and answers again as the run makes a summary: what is made then lacks that summary's
/// section, which goes behind it before the journal names the file.
#[tokio::test]
async fn core_e_051_made_only_as_the_run_makes_a_summary() -> TestResult {
    let whole = journal(4, "request 1")?;
    let place = tempfile::tempdir()?;
    let stored = Stored::new(whole.clone(), OPEN);
    stored.away.store(1, Ordering::SeqCst);
    let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
    let after = summed_up((&cut(&whole)?, &whole), &filer, place.path()).await?;
    assert_eq!(stored.begun(), 2, "control: once at the start, once then");
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&after)?
    );
    assert!(named(&after));
    Ok(())
}

// TEST: CORE-E-051
/// The run makes a summary while the last page is being read, so the file ends one section too early. The next run makes it once
/// more, and until then nobody is sent to it for what it lacks.
#[tokio::test]
async fn core_e_051_one_section_behind_it_is_made_once_more() -> TestResult {
    let whole = journal(4, "request 1")?;
    let (stored, place) = (Stored::new(whole.clone(), 1), tempfile::tempdir()?);
    let filer = HistoryFiler::new(stored.clone(), 100, CancellationToken::new());
    let after = summed_up((&cut(&whole)?, &whole), &filer, place.path()).await?;
    // The reader never sees the run's own events.
    stored.gate.add_permits(OPEN);
    filer.settled().await;
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&whole)?,
        "control: one section behind"
    );
    assert!(!named(&after));

    (*stored.frames.lock().map_err(|_| "lock")?).clone_from(&after);
    let memory = cut(&after)?;
    let given = run(&memory, &filer, place.path()).await?;
    assert!(
        given.contains(NOT_YET) && !given.contains(SEARCH),
        "{given}"
    );
    filer.settled().await;
    assert_eq!(stored.begun(), 2, "once more, no oftener");
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&after)?
    );
    let given = run(&memory, &filer, place.path()).await?;
    assert!(
        given.contains(SEARCH) && !given.contains(NOT_YET),
        "{given}"
    );
    assert_eq!(stored.begun(), 2);
    Ok(())
}

/// Where the file lies while it is made.
fn half(place: &Path) -> std::path::PathBuf {
    place.join(".tqa/conversation/.history.md.pages")
}

/// One run on `memory` that begins or awaits a making, until that has ended; what the run was told of the file.
async fn told(
    memory: &[ServerFrame],
    filer: &Arc<HistoryFiler>,
    place: &Path,
) -> Fallible<&'static str> {
    let given = run(memory, filer, place).await?;
    filer.settled().await;
    Ok(if given.contains(NOT_YET) {
        "being made"
    } else if given.contains(SEARCH) {
        "there"
    } else {
        "nothing"
    })
}

// TEST: CORE-E-051
/// The gateway refuses twice. Only the first run says that the file is on its way; the next ones begin it again and promise
/// nothing, until it is there. Once it was, a lost file may be promised again.
#[tokio::test]
async fn core_e_051_after_a_failure_nothing_is_promised() -> TestResult {
    let whole = journal(5, "request 1")?;
    let (memory, place) = (cut(&whole)?, tempfile::tempdir()?);
    let stored = Stored::new(whole.clone(), OPEN);
    stored.away.store(2, Ordering::SeqCst);
    let filer = HistoryFiler::new(stored, 100, CancellationToken::new());
    let mut all = Vec::new();
    for _ in 0..4 {
        all.push(told(&memory, &filer, place.path()).await?);
    }
    assert_eq!(all, ["being made", "nothing", "nothing", "there"]);
    assert!(!half(place.path()).exists());
    std::fs::remove_file(place.path().join(HISTORY))?;
    assert_eq!(told(&memory, &filer, place.path()).await?, "being made");
    assert_eq!(
        std::fs::read_to_string(place.path().join(HISTORY))?,
        wanted(&whole)?
    );
    Ok(())
}

// TEST: CORE-E-051
/// The disk takes nothing: then nothing is promised at all.
#[tokio::test]
async fn core_e_051_a_disk_that_takes_nothing_promises_nothing() -> TestResult {
    let whole = journal(5, "request 1")?;
    let (memory, place) = (cut(&whole)?, tempfile::tempdir()?);
    let filer = HistoryFiler::new(Stored::new(whole, OPEN), 100, CancellationToken::new());
    // The task's folder can't be made: a file has its name.
    let folder = place.path().join(".tqa/conversation");
    std::fs::create_dir_all(place.path().join(".tqa"))?;
    std::fs::write(&folder, "taken")?;
    assert_eq!(told(&memory, &filer, place.path()).await?, "nothing");
    assert_eq!(told(&memory, &filer, place.path()).await?, "nothing");
    std::fs::remove_file(&folder)?;
    assert_eq!(told(&memory, &filer, place.path()).await?, "being made");
    assert_eq!(told(&memory, &filer, place.path()).await?, "there");
    Ok(())
}

// TEST: CORE-E-051
/// The environment ended in the middle, and the next one begins with half a file there.
#[tokio::test]
async fn core_e_051_a_making_that_was_cut_off_is_remembered() -> TestResult {
    let whole = journal(5, "request 1")?;
    let (memory, place) = (cut(&whole)?, tempfile::tempdir()?);
    let (stored, shutdown) = (Stored::new(whole.clone(), 1), CancellationToken::new());
    let filer = HistoryFiler::new(stored, 100, shutdown.clone());
    let given = run(&memory, &filer, place.path()).await?;
    assert!(given.contains(NOT_YET), "{given}");
    shutdown.cancel();
    filer.settled().await;
    assert!(half(place.path()).exists() && !place.path().join(HISTORY).exists());

    let filer = HistoryFiler::new(Stored::new(whole, OPEN), 100, CancellationToken::new());
    assert_eq!(told(&memory, &filer, place.path()).await?, "nothing");
    assert_eq!(told(&memory, &filer, place.path()).await?, "there");
    Ok(())
}

/// How a run's own view names the file while it is being made.
const MARKED: &str = ".tqa/conversation/history.md (being made)";

// TEST: CORE-E-067
/// A run that was told that the file is being made makes a summary itself. The journal's summary says nothing of that: it
/// stays for good, also when the file never comes.
#[tokio::test]
async fn core_e_067_the_journal_never_says_that_the_file_is_being_made() -> TestResult {
    for paths in [&[][..], &[HISTORY][..], &[MARKED][..]] {
        let whole = with_paths(journal(4, "request 1")?, paths);
        let (stored, place) = (Stored::new(whole.clone(), 1), tempfile::tempdir()?);
        let filer = HistoryFiler::new(stored.clone(), 100, CancellationToken::new());
        let after = summed_up((&cut(&whole)?, &whole), &filer, place.path()).await?;
        let made = after[whole.len()..].iter().filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::Compaction { summary, .. },
                ..
            } => Some(&summary.key_paths),
            _ => None,
        });
        for paths in made {
            assert!(!paths.iter().any(|path| path == MARKED), "{paths:?}");
        }
        stored.gate.close();
        filer.settled().await;
    }
    Ok(())
}

// TEST: CORE-E-067
/// One that is in a journal already, from before: a run whose file can't be made doesn't promise it, and one whose file is
/// there sends the model to it.
#[tokio::test]
async fn core_e_067_an_old_mark_promises_nothing() -> TestResult {
    let whole = with_paths(journal(4, "request 1")?, &[MARKED]);
    let (memory, place) = (cut(&whole)?, tempfile::tempdir()?);
    let stored = Stored::new(whole, OPEN);
    stored.away.store(1, Ordering::SeqCst);
    let filer = HistoryFiler::new(stored, LATER, CancellationToken::new());
    let given = run(&memory, &filer, place.path()).await?;
    assert!(!given.contains(HISTORY), "{given}");
    let given = run(&memory, &filer, place.path()).await?;
    assert!(
        given.contains(SEARCH) && !given.contains(NOT_YET),
        "{given}"
    );
    Ok(())
}
