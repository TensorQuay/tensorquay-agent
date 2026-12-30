//! CORE-E-071: a task's long first message is cut only while the file that holds the rest of it is there (found by reading on
//! 30 Dec 2026: going back takes the file away, and the model was still sent to it for the middle of its first instructions).
mod stored_journal;
mod support;
use std::{fs::Permissions, os::unix::fs::PermissionsExt, path::Path};
use stored_journal::*;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_context::{HeldBound, from_summary, recorded_history_with};
use tqa_core::{HistoryFiler, RunOutcome, Runner};
use tqa_testkit::FakeTool;
use tqa_tools::{ToolRegistry, ToolSpec};
use tqa_types::{Event, LeftOutPart, Seq, ServerFrame};

const LATER: u64 = 1_000_000;
const MIDDLE: &str = "RULE-TWO: never touch the folder archive.";

fn long(bytes: usize) -> String {
    let half = "entry; ".repeat(bytes / 14);
    format!("RULE-ONE: a list follows.\n{half}\n{MIDDLE}\n{half}\nRULE-THREE: end with HERON.")
}

/// `whole`, and then its person goes back to before `request` and on from `next`.
fn left_out(whole: &[ServerFrame], request: &str, next: &str) -> Fallible<Vec<ServerFrame>> {
    let at = |text: &str| {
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
        from: at(request).ok_or("no such message")?,
        through: at(next).and_then(Seq::previous).ok_or("no next one")?,
    }];
    let mut choice = history(vec![Event::HistoryLeftOut { parts }])?;
    if let Some(ServerFrame::Event { seq, .. }) = choice.first_mut() {
        *seq = Seq::from(whole.len() as u64 + 1);
    }
    Ok([whole, &choice].concat())
}

fn filer(stored: std::sync::Arc<Stored>, from: u64) -> std::sync::Arc<HistoryFiler> {
    HistoryFiler::new(stored, from, CancellationToken::new())
}

fn file(place: &Path) -> String {
    std::fs::read_to_string(place.join(HISTORY)).unwrap_or_default()
}

// TEST: CORE-E-071
/// The new file can't be made yet: the message is whole. Once the file is there, it is cut and the model is sent there.
#[tokio::test]
async fn core_e_071_without_its_file_the_first_message_is_whole() -> TestResult {
    let before = journal(5, &long(24 * 1024))?;
    let whole = left_out(&before, "request 3", "request 5")?;
    for memory in [whole.clone(), from_summary(&whole).ok_or("it wasn't cut")?] {
        let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
        let filer = filer(stored.clone(), 100);
        stored.away.store(2, std::sync::atomic::Ordering::SeqCst);
        for told in [NOT_YET, "RULE-ONE"] {
            let given = run(&memory, &filer, place.path()).await?;
            assert!(given.contains(told), "control: {given}");
            assert_eq!(file(place.path()), "", "control: no file");
            assert!(given.contains(MIDDLE), "cut, and the file isn't there");
            filer.settled().await;
        }
        run(&memory, &filer, place.path()).await?;
        filer.settled().await;
        assert!(file(place.path()).contains(MIDDLE), "control: it is filed");
        let given = run(&memory, &filer, place.path()).await?;
        assert!(given.contains(SEARCH), "{given}");
        assert!(!given.contains(MIDDLE), "whole, and the file is there");
    }
    Ok(())
}

// TEST: CORE-E-071
/// Only the run's own view says that nothing is filed: the task's memory comes back as it was given, or the message would stay
/// whole for good.
#[tokio::test]
async fn core_e_071_the_memory_comes_back_as_it_was() -> TestResult {
    let whole = left_out(&journal(5, &long(24 * 1024))?, "request 3", "request 5")?;
    for memory in [whole.clone(), from_summary(&whole).ok_or("it wasn't cut")?] {
        let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
        stored.gate.close();
        let mut h = Harness::new(vec![answer()], ToolRegistry::new())?;
        h.sink_with(MemorySink::new(&memory));
        h.deps.filer = Some(filer(stored, 100));
        h.deps.spill_dir = place.path().join(".tqa/conversation/spill");
        let provider = h.provider.clone();
        let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
        let (outcome, back) = Runner::new(h.deps)?
            .run_owned(memory.clone(), Some(said("go on")), cancel, shutdown)
            .await;
        assert_eq!(outcome?, RunOutcome::Completed);
        let asked = format!("{:?}", provider.requests()[0].messages);
        assert!(asked.contains(MIDDLE), "control: whole in this run");
        assert!(back == memory, "the memory was changed");
    }
    Ok(())
}

// TEST: CORE-E-071
/// One that would fill the window stays cut: whole, the task could never go on (CORE-E-047). It says that the rest can't be read
/// just now, and names no file.
#[tokio::test]
async fn core_e_071_one_that_would_fill_the_window_stays_cut() -> TestResult {
    let whole = left_out(&journal(5, &long(60 * 1024))?, "request 3", "request 5")?;
    let memory = from_summary(&whole).ok_or("it wasn't cut")?;
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    stored.gate.close();
    let given = run_in(Some(32_768), &memory, &filer(stored, LATER), place.path()).await?;
    assert!(
        !given.contains(MIDDLE) && given.contains("RULE-ONE"),
        "{given}"
    );
    assert!(given.contains("can't be read just now"), "{given}");
    assert!(
        !given.contains("history file") && !given.contains(HISTORY),
        "{given}"
    );
    Ok(())
}

/// A run of `steps` steps, each with a result of `result` bytes, on `memory`, with a system text and tools of `fixed` bytes in
/// all; the requests of its steps and how many summaries it journaled.
async fn worked(
    memory: &[ServerFrame],
    filer: std::sync::Arc<HistoryFiler>,
    place: &Path,
    (steps, result, fixed): (usize, usize, usize),
) -> Fallible<(Vec<String>, usize)> {
    let mut tools = ToolRegistry::new();
    let results = (1..=steps)
        .map(|step| output(&format!("part {step} {}", "r".repeat(result)), 0))
        .collect();
    tools.register(fake("read_file", true, results)?)?;
    for number in 1..=8 {
        let described = ToolSpec {
            description: "d".repeat(fixed / 16),
            ..spec(&format!("other_{number}"), true)?
        };
        tools.register(std::sync::Arc::new(FakeTool::new(described, Vec::new())))?;
    }
    // A summary's request takes a reply as a step's does: it isn't one, so the runtime's own summary stands in.
    let names: Vec<(String, String)> = (1..=steps)
        .map(|step| (format!("c-{step}"), format!(r#"{{"path":"{step}.md"}}"#)))
        .collect();
    let script = names
        .iter()
        .map(|(id, path)| calls(&[(id.as_str(), "read_file", path.as_str())]))
        .chain((0..4).map(|_| answer()))
        .collect();
    let mut h = Harness::new(script, tools)?;
    h.deps.prompt.system = "s".repeat(fixed / 2);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(memory));
    h.deps.filer = Some(filer);
    h.deps.spill_dir = place.join(".tqa/conversation/spill");
    let (provider, sink) = (h.provider.clone(), h.sink.clone());
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let outcome = Runner::new(h.deps)?
        .run(memory, Some(said("go on with the parts")), cancel, shutdown)
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let asked = provider
        .requests()
        .iter()
        .filter(|request| !request.tools.is_empty())
        .map(|request| format!("{:?}", request.messages))
        .collect();
    let summaries = sink.events()[memory.len()..]
        .iter()
        .filter(|event| matches!(event, Event::Compaction { .. }))
        .count();
    Ok((asked, summaries))
}

// TEST: CORE-E-071
/// A message of a third of the window, a system text and tools of real size, a summary and long work, while the file can't be
/// made, now or ever: the task goes on as well as with the file, and pays for no summary more (found by reading on 30 Dec 2026).
#[tokio::test]
async fn core_e_071_whole_it_costs_no_summary_more() -> TestResult {
    let whole = journal(3, &long(42_000))?;
    let memory = from_summary(&whole).ok_or("it wasn't cut")?;
    let work = (10, 5000, 28_000);
    let place = tempfile::tempdir()?;
    let stored = Stored::new(whole.clone(), OPEN);
    let (_, with_file) = worked(&memory, filer(stored, LATER), place.path(), work).await?;
    assert!(file(place.path()).contains(MIDDLE), "control: it is filed");
    let away = Stored::new(whole.clone(), OPEN);
    away.gate.close();
    let never = HistoryFiler::bounded(
        Stored::new(whole.clone(), OPEN),
        LATER,
        HeldBound {
            frames: 10,
            bytes: 1000,
        },
        CancellationToken::new(),
    );
    for (what, filer) in [("not now", filer(away, LATER)), ("never", never)] {
        let place = tempfile::tempdir()?;
        let (_, summaries) = worked(&memory, filer, place.path(), work).await?;
        assert_eq!(file(place.path()), "", "control, {what}: no file");
        assert!(
            summaries <= with_file,
            "{what}: {summaries} summaries, {with_file} with the file"
        );
    }
    Ok(())
}

// TEST: CORE-E-071
/// Whole as long as there is room. The step that would need a summary for it has it cut again instead, and so has every later
/// one of the run; the next run looks anew.
#[tokio::test]
async fn core_e_071_it_is_cut_again_before_a_summary_is_made() -> TestResult {
    let whole = journal(3, &long(24 * 1024))?;
    let memory = from_summary(&whole).ok_or("it wasn't cut")?;
    let (stored, place) = (Stored::new(whole, OPEN), tempfile::tempdir()?);
    stored.gate.close();
    let filer = filer(stored, LATER);
    for run in 1..=2 {
        let (asked, summaries) =
            worked(&memory, filer.clone(), place.path(), (11, 5000, 4000)).await?;
        assert_eq!(summaries, 0, "run {run}: a summary was made");
        assert_eq!(asked.len(), 12, "control: every step was asked");
        let cut = asked
            .iter()
            .position(|request| !request.contains(MIDDLE))
            .ok_or("it was never cut")?;
        assert!(cut > 1, "run {run}: there was room");
        assert!(
            asked[cut..]
                .iter()
                .all(|request| !request.contains(MIDDLE)
                    && request.contains("can't be read just now")),
            "run {run}: whole again"
        );
    }
    Ok(())
}

// TEST: CORE-E-071
/// Work so long that it needs a summary after the message was cut again: the summary makes room, and still it isn't whole again
/// in this run, or it would be cut and shown in turn, each time a new beginning for the provider's cache.
#[tokio::test]
async fn core_e_071_a_summary_in_the_run_does_not_bring_it_back() -> TestResult {
    let whole = journal(3, &long(24 * 1024))?;
    let memory = from_summary(&whole).ok_or("it wasn't cut")?;
    let (stored, place) = (Stored::new(whole, OPEN), tempfile::tempdir()?);
    stored.gate.close();
    let (asked, summaries) = worked(
        &memory,
        filer(stored, LATER),
        place.path(),
        (24, 5000, 4000),
    )
    .await?;
    assert!(summaries > 0, "control: a summary was needed");
    let whole = asked
        .iter()
        .take_while(|request| request.contains(MIDDLE))
        .count();
    assert!(whole > 0, "control: there was room at first");
    assert!(
        asked[whole..]
            .iter()
            .all(|request| !request.contains(MIDDLE)),
        "whole again"
    );
    Ok(())
}

// TEST: CORE-E-071
/// The file is there, and the folder takes nothing any more: the run's own summary can't be filed and sends nobody to the file.
/// Shown whole then, the message would fill the window at once; it stays cut, and the run ends well.
#[tokio::test]
async fn core_e_071_after_a_summary_that_cannot_be_filed_it_needs_room_too() -> TestResult {
    let whole = journal(3, &long(42_000))?;
    let memory = from_summary(&whole).ok_or("it wasn't cut")?;
    let work = (10, 5000, 28_000);
    let place = tempfile::tempdir()?;
    let made = filer(Stored::new(whole, OPEN), LATER);
    run(&memory, &made, place.path()).await?;
    assert!(file(place.path()).contains(MIDDLE), "control: it is filed");
    let folder = place.path().join(".tqa/conversation");
    std::fs::set_permissions(&folder, Permissions::from_mode(0o500))?;
    let done = worked(&memory, made, place.path(), work).await;
    std::fs::set_permissions(&folder, Permissions::from_mode(0o700))?;
    let (asked, summaries) = done?;
    assert_eq!(summaries, 1, "as with a file that can be written");
    assert!(asked.iter().all(|request| !request.contains(MIDDLE)));
    Ok(())
}

// TEST: CORE-E-071
/// The person goes back once more while the file for their first choice is being made. That making ends for the new choice and
/// didn't fail: the next file is on its way, and the model hears so.
#[tokio::test]
async fn core_e_071_a_making_that_a_new_choice_ended_did_not_fail() -> TestResult {
    let first = left_out(&journal(6, &long(24 * 1024))?, "request 5", "request 6")?;
    let second = left_out(&first, "request 3", "request 6")?;
    let (stored, place) = (Stored::new(second.clone(), 3), tempfile::tempdir()?);
    let filer = filer(stored.clone(), 100);
    for whole in [&first, &second] {
        let memory = from_summary(whole).ok_or("it wasn't cut")?;
        let given = run(&memory, &filer, place.path()).await?;
        assert!(given.contains(NOT_YET), "{given}");
        assert!(given.contains(MIDDLE), "cut, and the file isn't there");
        stored.used_up().await;
    }
    stored.gate.add_permits(OPEN);
    filer.settled().await;
    assert!(file(place.path()).starts_with(&recorded_history_with(&second, true)?));
    Ok(())
}
