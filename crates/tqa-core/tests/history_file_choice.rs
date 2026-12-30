//! CORE-E-055: the task's history file tells nothing of what the person left out (ADR-0048), and one made for another choice is
//! gone before the model is asked anything: the agent may search it.
mod stored_journal;
mod support;
use std::{fs::Permissions, os::unix::fs::PermissionsExt, path::Path};
use stored_journal::*;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_context::{
    Filed, filed, from_summary, recorded_history, summarised_through, write_history_as,
};
use tqa_core::{HistoryFiler, RunOutcome, Runner};
use tqa_tools::ToolRegistry;
use tqa_types::{Event, LeftOutPart, Seq, ServerFrame};

const FOLDER: &str = ".tqa/conversation";
/// Stands only in the third run's results, which are left out.
const WORD: &str = " of 3 ";
const LATER: u64 = 1_000_000;

/// Five runs, and then the third is left out; how many events there were before that.
fn third_left_out() -> Fallible<(Vec<ServerFrame>, usize)> {
    let mut whole = journal(5, "request 1")?;
    let before = whole.len();
    let message = |text: &str| {
        whole.iter().find_map(|frame| match frame {
            ServerFrame::Event {
                seq,
                event: Event::MessageUser { text: said, .. },
                ..
            } if said == text => Some(*seq),
            _ => None,
        })
    };
    let from = message("request 3").ok_or("no third")?;
    let through = message("request 5")
        .and_then(Seq::previous)
        .ok_or("no fifth")?;
    let parts = vec![LeftOutPart { from, through }];
    let mut choice = history(vec![Event::HistoryLeftOut { parts }])?;
    if let Some(ServerFrame::Event { seq, .. }) = choice.first_mut() {
        *seq = Seq::from(before as u64 + 1);
    }
    whole.extend(choice);
    Ok((whole, before))
}
/// The file of `whole` as it stands before the choice, put into `workspace`.
fn put_older(whole: &[ServerFrame], workspace: &Path) -> TestResult {
    let through = summarised_through(whole).ok_or("no summary")?;
    let filed = Filed {
        through,
        first_message: false,
        choice: None,
    };
    let text = recorded_history(whole)?;
    assert!(text.contains(WORD), "control");
    Ok(write_history_as(
        &workspace.join(FOLDER),
        &text,
        false,
        filed,
    )?)
}
fn text(workspace: &Path) -> String {
    std::fs::read_to_string(workspace.join(HISTORY)).unwrap_or_default()
}
/// What the memory has: the whole, or as it is cut.
fn memories(whole: &[ServerFrame]) -> Fallible<[Vec<ServerFrame>; 2]> {
    Ok([whole.to_vec(), from_summary(whole).ok_or("it wasn't cut")?])
}

// TEST: CORE-E-055
/// The file of before the choice is made anew, from memory and from the stored journal; it says of which choice it is, and the
/// next run leaves it alone.
#[tokio::test]
async fn core_e_055_the_file_is_made_for_the_choice_in_force() -> TestResult {
    let (whole, before) = third_left_out()?;
    for memory in memories(&whole)? {
        let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
        put_older(&whole[..before], place.path())?;
        let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
        for number in 1..=2 {
            let given = run(&memory, &filer, place.path()).await?;
            assert!(given.contains(SEARCH), "run {number}: {given}");
            let made = text(place.path());
            assert!(!made.contains(WORD), "run {number}");
            assert!(made.starts_with(&recorded_history(&whole)?), "run {number}");
            let says = filed(&place.path().join(FOLDER))?.ok_or("no last line")?;
            assert_eq!(says.choice, Some(Seq::from(whole.len() as u64)));
            assert_eq!(Some(says.through), summarised_through(&whole));
        }
        assert!(stored.begun() <= 2, "the second run made it again");
    }
    Ok(())
}

// TEST: CORE-E-055
/// A long task's file is made beside the run: the old one is gone when the model is asked, and a making for what stood before
/// the choice ends without a file.
#[tokio::test]
async fn core_e_055_the_old_file_is_gone_while_the_new_one_is_made() -> TestResult {
    let (whole, before) = third_left_out()?;
    let [_, memory] = memories(&whole)?;
    let older = from_summary(&whole[..before]).ok_or("it wasn't cut")?;
    for being_made in [false, true] {
        let (stored, place) = (Stored::new(whole.clone(), 6), tempfile::tempdir()?);
        let filer = HistoryFiler::new(stored.clone(), 100, CancellationToken::new());
        if being_made {
            // Before the choice: its making stands still after some pages.
            let given = run(&older, &filer, place.path()).await?;
            assert!(given.contains(NOT_YET), "control: {given}");
            stored.used_up().await;
        } else {
            put_older(&whole[..before], place.path())?;
        }
        // Twice: the second run finds the new one being made, and leaves it alone.
        for pages in [20, 0] {
            let given = run(&memory, &filer, place.path()).await?;
            assert!(!given.contains(SEARCH), "{given}");
            assert_eq!(text(place.path()), "", "the old one is still there");
            // The choices are read, and the writing has begun: the journal has 17 pages.
            stored.gate.add_permits(pages);
            stored.used_up().await;
        }
        for entry in std::fs::read_dir(place.path().join(FOLDER))? {
            let path = entry?.path();
            let told = path.is_file() && std::fs::read_to_string(&path)?.contains(WORD);
            assert!(!told, "{} tells of it", path.display());
        }
        stored.gate.add_permits(OPEN);
        filer.settled().await;
        let made = text(place.path());
        assert!(made.starts_with(&recorded_history(&whole)?), "{being_made}");
        assert!(!made.contains(WORD));
    }
    Ok(())
}

// TEST: CORE-E-055
/// An old file that can't be taken away: nothing is sent, as the agent could read there what the person took out.
#[tokio::test]
async fn core_e_055_nothing_is_sent_while_the_old_file_stays() -> TestResult {
    let (whole, before) = third_left_out()?;
    let place = tempfile::tempdir()?;
    put_older(&whole[..before], place.path())?;
    let folder = place.path().join(FOLDER);
    std::fs::set_permissions(&folder, Permissions::from_mode(0o500))?;
    let mut h = Harness::new(vec![answer()], ToolRegistry::new())?;
    h.sink_with(MemorySink::new(&whole));
    h.deps.spill_dir = folder.join("spill");
    let provider = h.provider.clone();
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let outcome = Runner::new(h.deps)?
        .run(&whole, Some(said("go on")), cancel, shutdown)
        .await;
    std::fs::set_permissions(&folder, Permissions::from_mode(0o700))?;
    let outcome = outcome?;
    assert!(
        matches!(&outcome, RunOutcome::Failed { reason, .. } if reason.contains("history file") && reason.contains("bring everything back")),
        "{outcome:?}"
    );
    assert!(provider.requests().is_empty());
    Ok(())
}

// TEST: CORE-E-064
/// Whoever keeps the journal hasn't stored the newest choice yet, as while the runtime's line is down. No file is made then: it
/// would hold what the person has just taken out, and say that it is of the new choice. Once the choice is stored it is made.
#[tokio::test]
async fn core_e_064_no_file_is_made_without_the_newest_choice() -> TestResult {
    let (whole, before) = third_left_out()?;
    let [_, memory] = memories(&whole)?;
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    let knows = |seq: usize| -> TestResult {
        *stored.knows.lock().map_err(|_| "lock")? = Some(Seq::from(seq as u64));
        Ok(())
    };
    let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
    knows(before)?;
    let given = run(&memory, &filer, place.path()).await?;
    assert!(!given.contains(SEARCH), "sent to a file: {given}");
    assert!(
        !text(place.path()).contains(WORD),
        "what was taken out came back"
    );
    assert_eq!(text(place.path()), "");

    knows(whole.len())?;
    let given = run(&memory, &filer, place.path()).await?;
    assert!(given.contains(SEARCH), "{given}");
    let made = text(place.path());
    assert!(made.starts_with(&recorded_history(&whole)?));
    assert!(!made.contains(WORD));
    Ok(())
}

// TEST: CORE-E-065
/// The person goes back before the task has any summary. Its first one names a history file, which holds the turns it replaced
/// and nothing of what was taken out.
#[tokio::test]
async fn core_e_065_the_first_summary_after_going_back_has_its_file() -> TestResult {
    let mut whole = turns_without_a_summary()?;
    let message = |text: &str| {
        whole.iter().find_map(|frame| match frame {
            ServerFrame::Event {
                seq,
                event: Event::MessageUser { text: said, .. },
                ..
            } if said == text => Some(*seq),
            _ => None,
        })
    };
    let parts = vec![LeftOutPart {
        from: message("request 3").ok_or("no third")?,
        through: message("request 4")
            .and_then(Seq::previous)
            .ok_or("no fourth")?,
    }];
    let last = whole.len() as u64;
    let mut choice = history(vec![Event::HistoryLeftOut { parts }])?;
    if let Some(ServerFrame::Event { seq, .. }) = choice.first_mut() {
        *seq = Seq::from(last + 1);
    }
    whole.extend(choice);
    let memory = from_summary(&whole).ok_or("nothing is put away")?;
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    let filer = HistoryFiler::new(stored, LATER, CancellationToken::new());
    let events = summed_up(&memory, &filer, place.path()).await?;
    let summary = events
        .iter()
        .find_map(|event| match event {
            Event::Compaction { summary, .. } => Some(summary),
            _ => None,
        })
        .ok_or("control: no summary was made")?;
    assert!(
        summary.key_paths.iter().any(|path| path == HISTORY),
        "{summary:?}"
    );
    let made = text(place.path());
    assert!(made.contains("line 1 of 1 "), "the first turn: {made}");
    assert!(!made.contains(WORD), "what was taken out");
    Ok(())
}

// TEST: CORE-E-068
/// The person goes back, and the file of before is taken away; the new one can't be made yet, as the choice isn't stored. The
/// summary that counts names the file from before: the model isn't sent to one that is gone. Once it is made, it is.
#[tokio::test]
async fn core_e_068_nobody_is_sent_to_a_file_that_is_gone() -> TestResult {
    let (whole, before) = third_left_out()?;
    let whole = with_paths(whole, &[HISTORY]);
    let [_, memory] = memories(&whole)?;
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    put_older(&whole[..before], place.path())?;
    *stored.knows.lock().map_err(|_| "lock")? = Some(Seq::from(before as u64));
    let filer = HistoryFiler::new(stored.clone(), LATER, CancellationToken::new());
    let given = run(&memory, &filer, place.path()).await?;
    assert_eq!(text(place.path()), "", "control: it is gone");
    assert!(!given.contains(HISTORY), "sent to it: {given}");

    *stored.knows.lock().map_err(|_| "lock")? = Some(Seq::from(whole.len() as u64));
    let given = run(&memory, &filer, place.path()).await?;
    assert!(given.contains(SEARCH), "{given}");
    assert!(!text(place.path()).contains(WORD));
    Ok(())
}
