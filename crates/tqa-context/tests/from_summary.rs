//! CTX-U-035, CTX-U-036: a task's history from its last summary on gives what the whole of it gives.
//! A task's environment loaded every event the task ever had, so it needed more memory and more time with each day (measured
//! on 26 Dec 2026: 100 MiB of history ended an environment of 512 MiB). [`from_summary`] leaves out what no reader needs any
//! more: it begins with the message that opened the run in which the last summary's boundary lies, and one event before it,
//! `history.head`, holds the few facts from earlier. The judge is the whole journal: the same messages for the model, the same
//! place to go on, the same next summary.
#[path = "support/by_chance.rs"]
mod by_chance;
use by_chance::*;
use proptest::prelude::*;
use tqa_context::{
    COMPACT_MIN_KEEP_TURNS, COMPACTION_SUMMARY_PREFIX, HeldBound, HistoryPages, HistoryPagesError,
    RUN_NOTES_PREFIX, first_message_filed, from_summary, plan_compaction_keeping, project,
    project_turn, recorded_history_with, resume_point, summarised_through,
};
use tqa_types::{COMPACT_KEEP_TURNS, Event, Seq, ServerFrame, ToolStatus};

/// More than any journal here.
const ANY: HeldBound = HeldBound {
    frames: usize::MAX,
    bytes: usize::MAX,
};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    // TEST: CTX-U-035
    /// Wherever a journal can end, also in the middle of a step, its cut gives what the whole of it gives. And it goes on
    /// doing so with every event that comes after it: a runtime keeps the cut and adds to it, and cuts it again.
    #[test]
    fn ctx_u_035_from_the_last_summary_on_nothing_is_missing(
        runs in prop::collection::vec(any_run(), 1..7),
        places in prop::collection::vec(any::<prop::sample::Index>(), 8),
    ) {
        let (whole, _) = played(&runs).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let mut ends: Vec<usize> = places.iter().map(|place| place.index(whole.len()) + 1).collect();
        ends.push(whole.len());
        ends.sort_unstable();
        let mut kept: Option<(usize, Vec<ServerFrame>)> = None;
        for end in ends {
            let whole = &whole[..end];
            if let Some((since, cut)) = &mut kept {
                cut.extend_from_slice(&whole[*since..]);
                *since = end;
                // Newer than the head it has: its summary may be an older one until it is cut again.
                prop_assert_eq!(project_turn(cut), project_turn(whole), "a cut that went on");
                prop_assert_eq!(resume_point(cut), resume_point(whole));
                for keep in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
                    prop_assert_eq!(
                        plan_compaction_keeping(cut, keep),
                        plan_compaction_keeping(whole, keep),
                        "the next summary after a cut that went on"
                    );
                }
                let again = from_summary(cut).unwrap_or_else(|| cut.clone());
                prop_assert_eq!(Some(again), from_summary(whole), "a cut that is cut again");
            }
            let Some(cut) = from_summary(whole) else {
                prop_assert!(kept.is_none(), "a task that was cut once can always be cut");
                continue;
            };
            same(&cut, whole).map_err(|what| TestCaseError::fail(format!("{what} at {end}")))?;
            kept = Some((end, cut));
        }
    }
}

/// Cuts and holds against the whole; the sequence of the first event behind the head.
fn cut_at(whole: &[ServerFrame]) -> Fallible<(Vec<ServerFrame>, Seq)> {
    let cut = from_summary(whole).ok_or("it wasn't cut")?;
    same(&cut, whole)?;
    let begin = head(&cut)?.begin;
    Ok((cut, begin))
}

// TEST: CTX-U-036
/// Control for the case by chance: a long task's cut is a small part of it, and begins where the rule says.
#[test]
fn ctx_u_036_a_long_task_is_cut_to_its_last_runs() -> TestResult {
    let mut runs = vec![plain(reads(12, &[(9, 6)])); 9];
    runs.push(plain(reads(3, &[])));
    let (whole, begins) = played(&runs)?;
    let (cut, begin) = cut_at(&whole)?;
    assert_eq!(begin, begins[8], "the run with the last summary");
    assert!(
        cut.len() * 4 < whole.len(),
        "{} of {}",
        cut.len(),
        whole.len()
    );
    Ok(())
}

// TEST: CTX-U-036
/// Without a summary, and when the first message is where it would begin, there is nothing to leave out.
#[test]
fn ctx_u_036_a_young_task_stays_whole() -> TestResult {
    let (never, _) = played(&[plain(reads(9, &[])), plain(reads(9, &[]))])?;
    assert!(from_summary(&never).is_none());
    let (first, _) = played(&[plain(reads(20, &[(15, 6)]))])?;
    assert!(summarised_through(&first).is_some(), "control: summarised");
    assert!(from_summary(&first).is_none());
    assert!(from_summary(&[]).is_none());
    Ok(())
}

// TEST: CTX-U-036
/// An earlier summary of the same run ends before the beginning: its boundary is no turn of the cut, and it is no fault.
#[test]
fn ctx_u_036_an_earlier_summary_ends_before_the_beginning() -> TestResult {
    let runs = [plain(reads(8, &[])), plain(reads(24, &[(2, 6), (20, 6)]))];
    let (whole, begins) = played(&runs)?;
    let boundaries: Vec<Seq> = whole
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::Compaction { through_seq, .. },
                ..
            } => Some(*through_seq),
            _ => None,
        })
        .collect();
    assert!(
        boundaries.len() == 2 && boundaries[0] < begins[1] && boundaries[1] > begins[1],
        "control: {boundaries:?}"
    );
    assert_eq!(cut_at(&whole)?.1, begins[1]);
    Ok(())
}

// TEST: CTX-U-036
/// All that the summary replaced lies before the beginning: no turn of the cut is a replaced one, and the summary has to
/// be shown all the same.
#[test]
fn ctx_u_036_the_summary_is_shown_though_nothing_behind_the_beginning_is_replaced() -> TestResult {
    // Kept: the second run's first five steps; its message is pinned.
    let runs = [plain(reads(8, &[])), plain(reads(7, &[(6, 5)]))];
    let (whole, begins) = played(&runs)?;
    let through = summarised_through(&whole).ok_or("no summary")?;
    assert_eq!(
        Some(through),
        begins[1].next(),
        "control: it ends with the run's start"
    );
    let (cut, begin) = cut_at(&whole)?;
    assert_eq!(begin, begins[1]);
    let shown = project(&cut)?
        .iter()
        .filter(|message| message.text.starts_with(COMPACTION_SUMMARY_PREFIX))
        .count();
    assert_eq!(shown, 1);
    Ok(())
}

// TEST: CTX-U-036
/// The boundary lies right before a message: the run before it is loaded too, which is more than needed and never wrong.
#[test]
fn ctx_u_036_the_boundary_right_before_a_message() -> TestResult {
    // Kept: the third run's message and its five steps.
    let runs = [
        plain(reads(8, &[])),
        plain(reads(4, &[])),
        plain(reads(7, &[(6, 6)])),
    ];
    let (whole, begins) = played(&runs)?;
    let through = summarised_through(&whole).ok_or("no summary")?;
    assert_eq!(through.next(), Some(begins[2]), "control");
    assert_eq!(cut_at(&whole)?.1, begins[1]);
    Ok(())
}

// TEST: CTX-U-036
/// Notes written long ago stay with the model; a later try to write some that failed doesn't take their place.
#[test]
fn ctx_u_036_the_notes_of_long_ago() -> TestResult {
    let mut first = plain(reads(8, &[]));
    first.steps[2].1 = Turn::Notes(true);
    first.steps[5].1 = Turn::Notes(false);
    let (whole, begins) = played(&[first, plain(reads(9, &[])), plain(reads(20, &[(16, 6)]))])?;
    let (cut, begin) = cut_at(&whole)?;
    assert_eq!(begin, begins[2]);
    let notes = format!("notes by r-{}-3-1", begins[0]);
    assert_eq!(head(&cut)?.notes.as_deref(), Some(notes.as_str()));
    let pinned = |message: &tqa_context::Message| {
        message.text.starts_with(RUN_NOTES_PREFIX) && message.text.contains(&notes)
    };
    assert_eq!(
        project(&cut)?
            .iter()
            .filter(|message| pinned(message))
            .count(),
        1
    );
    Ok(())
}

// TEST: CTX-U-036
/// Notes that the model began in a try that broke off were never written, though a call of the second try has the same name and
/// ends well: servers name calls anew in each answer, and journals from before 18.6.3 have such names.
#[test]
fn ctx_u_036_notes_of_a_try_that_broke_off() -> TestResult {
    let mut first = plain(reads(8, &[]));
    first.steps[2].1 = Turn::Notes(true);
    first.steps[5].1 = Turn::Abandoned;
    let (whole, begins) = played(&[first, plain(reads(9, &[])), plain(reads(20, &[(16, 6)]))])?;
    let (cut, _) = cut_at(&whole)?;
    let notes = format!("notes by r-{}-3-1", begins[0]);
    assert_eq!(head(&cut)?.notes.as_deref(), Some(notes.as_str()));
    Ok(())
}

// TEST: CTX-U-036
/// Notes from before the beginning and notes written after the summary's boundary: the older ones are pinned and the newer
/// ones stand where they were written, each once.
#[test]
fn ctx_u_036_notes_on_both_sides() -> TestResult {
    let (mut first, mut last) = (plain(reads(8, &[])), plain(reads(20, &[(16, 6)])));
    first.steps[2].1 = Turn::Notes(true);
    last.steps[13].1 = Turn::Notes(true);
    let (whole, begins) = played(&[first, last])?;
    let (cut, _) = cut_at(&whole)?;
    let notes = [
        format!("notes by r-{}-3-1", begins[0]),
        format!("notes by r-{}-14-1", begins[1]),
    ];
    assert_eq!(
        head(&cut)?.notes.as_deref(),
        Some(notes[0].as_str()),
        "as they stood before the beginning"
    );
    // The runtime's own summary lists the calls it replaced, so it is left out here.
    let messages: Vec<_> = project(&cut)?
        .into_iter()
        .filter(|message| !message.text.starts_with(COMPACTION_SUMMARY_PREFIX))
        .collect();
    let texts = messages.iter().map(|message| message.text.as_str());
    let calls = messages.iter().flat_map(|message| &message.tool_calls);
    let given: String = texts
        .chain(calls.map(|call| call.arguments.as_str()))
        .collect();
    for notes in &notes {
        assert_eq!(given.matches(notes.as_str()).count(), 1, "{notes}");
    }
    Ok(())
}

// TEST: CTX-U-036
/// A long first message with a file: cut for the model since a summary that is itself long gone; its file is still named.
#[test]
fn ctx_u_036_a_long_first_message_filed_long_ago() -> TestResult {
    let first = Run {
        long: true,
        files: true,
        ..plain(reads(3, &[]))
    };
    let runs = [
        first,
        plain(reads(12, &[(10, 6)])),
        plain(reads(20, &[(16, 6)])),
        plain(reads(20, &[(16, 6)])),
    ];
    let (whole, begins) = played(&runs)?;
    let (cut, begin) = cut_at(&whole)?;
    assert_eq!(begin, begins[3]);
    assert!(head(&cut)?.first_message_filed);
    let text = &project(&cut)?[0].text;
    assert!(
        text.contains("are left out here") && text.contains("uploads/1.txt"),
        "{text}"
    );
    Ok(())
}

// TEST: CTX-U-036
/// A message that no run has answered yet, and a call that the last run left open.
#[test]
fn ctx_u_036_what_is_still_to_do() -> TestResult {
    let cut_off = Run {
        end: End::Cut,
        ..plain(reads(20, &[(16, 6)]))
    };
    let mut journal = Journal::default();
    journal.play(&plain(reads(9, &[])))?;
    journal.play(&cut_off)?;
    let open = resume_point(&journal.frames)?;
    assert!(
        matches!(&open, tqa_context::ResumePoint::Idle { dangling } if dangling.len() == 1),
        "control: {open:?}"
    );
    cut_at(&journal.frames)?;
    if let Some((run, step, call)) = journal.open.take() {
        journal.result(&run, step, &call, ToolStatus::Interrupted)?;
    }
    journal.message(false, true);
    let waits = resume_point(&journal.frames)?;
    assert!(
        matches!(waits, tqa_context::ResumePoint::StartRun { .. }),
        "control: {waits:?}"
    );
    cut_at(&journal.frames)?;
    Ok(())
}

// TEST: CTX-U-036
/// The last environment, the project's set-up and the newest count, all from before the beginning.
#[test]
fn ctx_u_036_what_the_head_keeps_of_the_rest() -> TestResult {
    let set_up = Run {
        before: Before::SetUp,
        ..plain(reads(2, &[]))
    };
    let environment = Run {
        before: Before::Environment,
        ..plain(reads(9, &[]))
    };
    let runs = [set_up, environment, plain(reads(20, &[(16, 6)]))];
    let (cut, _) = cut_at(&played(&runs)?.0)?;
    let head = head(&cut)?;
    assert!(head.set_up.is_some() && head.environment.is_some() && !head.counts.is_empty());
    Ok(())
}

// TEST: CTX-U-036
/// A new task's environment is journaled before its first message, and the summary then stands before that message: also when
/// what stood there is long gone.
#[test]
fn ctx_u_036_the_summary_stands_where_it_stood() -> TestResult {
    for (before, steps, place) in [(Before::Environment, 9, 0), (Before::Nothing, 9, 1)] {
        let first = Run {
            before,
            ..plain(reads(steps, &[]))
        };
        let (whole, _) = played(&[first, plain(reads(9, &[])), plain(reads(20, &[(16, 6)]))])?;
        let (cut, _) = cut_at(&whole)?;
        let shown = project(&cut)?;
        let at = shown
            .iter()
            .position(|message| message.text.starts_with(COMPACTION_SUMMARY_PREFIX));
        assert_eq!(at, Some(place), "{before:?}");
    }
    Ok(())
}

// TEST: CTX-U-036
/// A summary that took up nothing but the long first message, whose run ended before its first step: the model gets that
/// message cut, so it has to get the summary as well.
#[test]
fn ctx_u_036_a_summary_of_the_first_message_alone_is_shown() -> TestResult {
    let first = Run {
        long: true,
        end: End::Failed,
        ..plain(vec![])
    };
    // Kept: the second run's message and its first five steps.
    let (whole, begins) = played(&[first, plain(reads(8, &[(6, 6)]))])?;
    assert_eq!(
        summarised_through(&whole).and_then(Seq::next),
        Some(begins[1]),
        "control"
    );
    assert!(first_message_filed(&whole)?, "control: it is cut");
    let shown = project(&whole)?;
    assert!(
        shown[1].text.starts_with(COMPACTION_SUMMARY_PREFIX),
        "{}",
        shown[1].text
    );
    Ok(())
}

// TEST: CTX-U-036
/// The history file is never made from a cut history: it would lack what lies before the beginning and say that it is complete.
#[test]
fn ctx_u_036_no_file_is_made_from_a_part() -> TestResult {
    let (whole, _) = played(&[plain(reads(9, &[])), plain(reads(20, &[(16, 6)]))])?;
    let (cut, _) = cut_at(&whole)?;
    assert!(tqa_context::recorded_history(&whole).is_ok());
    assert!(tqa_context::recorded_history(&cut).is_err());
    Ok(())
}

// TEST: CTX-U-036
/// Nothing but the first message stood before the beginning, as its run ended before a step: the summary stands behind the
/// second run's message, whose steps it replaced.
#[test]
fn ctx_u_036_the_summary_stands_behind_the_beginning() -> TestResult {
    let first = Run {
        end: End::Failed,
        ..plain(vec![])
    };
    let (whole, begins) = played(&[first, plain(reads(20, &[(16, 6)]))])?;
    let (cut, begin) = cut_at(&whole)?;
    assert_eq!(begin, begins[1]);
    let shown = project(&cut)?;
    let at = shown
        .iter()
        .position(|message| message.text.starts_with(COMPACTION_SUMMARY_PREFIX));
    assert_eq!(at, Some(2), "the first message, the second, the summary");
    Ok(())
}

/// A long first message, a summary in its own run, and one with the same end in the second run, which says that it filed that
/// message. The later summaries can't file it, as the history file can't be written.
fn with_a_twin(last: Vec<(Option<usize>, Turn)>) -> Vec<Run> {
    let first = Run {
        long: true,
        ..plain(reads(12, &[(10, 6)]))
    };
    let second = Run {
        twin: Some((1, true)),
        unfiled: true,
        ..plain(last)
    };
    vec![first, second]
}

// TEST: CTX-U-036
/// A summary that every reader passes over, before the beginning: the head doesn't believe what it says it filed.
#[test]
fn ctx_u_036_the_head_passes_over_what_the_reader_passes_over() -> TestResult {
    let mut runs = with_a_twin(reads(3, &[]));
    runs.push(Run {
        unfiled: true,
        ..plain(reads(20, &[(16, 6)]))
    });
    let (whole, begins) = played(&runs)?;
    assert!(!first_message_filed(&whole)?, "control: nothing filed it");
    let (cut, begin) = cut_at(&whole)?;
    assert_eq!(begin, begins[2], "control: it lies before the beginning");
    assert!(!head(&cut)?.first_message_filed);
    Ok(())
}

// TEST: CTX-U-036
/// The same behind the beginning, while the one whose end it has lies before it: the cut knows it all the same.
#[test]
fn ctx_u_036_a_cut_passes_over_one_whose_elder_lies_before_it() -> TestResult {
    let (whole, begins) = played(&with_a_twin(reads(20, &[(16, 6)])))?;
    assert!(!first_message_filed(&whole)?, "control: nothing filed it");
    let (cut, begin) = cut_at(&whole)?;
    assert_eq!(
        begin, begins[1],
        "control: the elder lies before the beginning"
    );
    assert!(!first_message_filed(&cut)?);
    Ok(())
}

// TEST: CTX-U-036
/// A summary behind the beginning that ends before the last one from before it: no history, cut or whole.
#[test]
fn ctx_u_036_one_that_ends_earlier_is_refused_in_a_cut_too() -> TestResult {
    let (mut whole, _) = played(&with_a_twin(reads(20, &[(16, 6)])))?;
    let mut ends = whole.iter_mut().filter_map(|frame| match frame {
        ServerFrame::Event {
            event: Event::Compaction { through_seq, .. },
            ..
        } => Some(through_seq),
        _ => None,
    });
    let twin = ends.nth(1).ok_or("no second summary")?;
    *twin = twin.previous().ok_or("no earlier event")?;
    assert!(
        project_turn(&whole).is_err(),
        "control: the whole is refused"
    );
    let cut = from_summary(&whole).unwrap_or(whole);
    assert!(project_turn(&cut).is_err());
    Ok(())
}

/// The history file made page by page, and the most frames that stood in memory at once.
fn paged(
    whole: &[ServerFrame],
    first_message: bool,
    page: usize,
) -> Fallible<(String, usize, Option<Seq>)> {
    let mut text = Vec::new();
    let mut pages = HistoryPages::new(&mut text, first_message, Vec::new(), ANY);
    let mut most = 0;
    for frames in whole.chunks(page) {
        pages.take(frames.to_vec())?;
        most = most.max(pages.held());
    }
    let through = pages.finish()?;
    Ok((String::from_utf8(text)?, most, through))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    // TEST: CTX-U-042
    /// Whatever the journal and however its pages fall, the file is the one made from the whole of it, byte for byte.
    #[test]
    fn ctx_u_042_page_by_page_it_is_the_same_file(
        runs in prop::collection::vec(any_run(), 1..7),
        page in 1_usize..60,
        first_message in any::<bool>(),
    ) {
        let (whole, _) = played(&runs).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let wanted = recorded_history_with(&whole, first_message)
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        let (made, _, through) = paged(&whole, first_message, page)
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        prop_assert_eq!(made, wanted);
        prop_assert_eq!(through, summarised_through(&whole));
    }
}

// TEST: CTX-U-042
/// A task ten times as long needs no more memory for it.
#[test]
fn ctx_u_042_it_never_holds_more_than_the_last_runs() -> TestResult {
    let most = |count| -> Fallible<usize> {
        let (whole, _) = played(&vec![plain(reads(12, &[(9, 6)])); count])?;
        let (made, most, _) = paged(&whole, false, 20)?;
        assert_eq!(made, recorded_history_with(&whole, false)?, "control");
        assert_eq!(
            made.matches("## Turns summarised").count(),
            count,
            "control"
        );
        Ok(most)
    };
    let (short, long) = (most(6)?, most(60)?);
    assert!(short > 0 && long <= short, "{short} frames, then {long}");
    Ok(())
}

// TEST: CTX-U-042
/// A page that is missing, or a journal that is none: no file is said to be complete.
#[test]
fn ctx_u_042_a_missing_page_is_an_error() -> TestResult {
    let (whole, _) = played(&vec![plain(reads(12, &[(9, 6)])); 4])?;
    let mut text = Vec::new();
    let mut pages = HistoryPages::new(&mut text, false, Vec::new(), ANY);
    pages.take(whole[..40].to_vec())?;
    let rest = pages
        .take(whole[60..].to_vec())
        .and_then(|()| pages.finish().map(|_| ()));
    assert!(rest.is_err());
    Ok(())
}

// TEST: CTX-U-043
/// What is held at once has a bound (found by reading on 30 Dec 2026): a stretch without a summary that is longer is an error,
/// never a kill in a small environment. A tool's output counts as the memory holds it, without its text.
#[test]
fn ctx_u_043_what_is_held_at_once_has_a_bound() -> TestResult {
    let take = |whole: &[ServerFrame], bound| -> Result<String, HistoryPagesError> {
        let mut text = Vec::new();
        let mut pages = HistoryPages::new(&mut text, false, Vec::new(), bound);
        for frames in whole.chunks(20) {
            pages.take(frames.to_vec())?;
        }
        pages.finish()?;
        Ok(String::from_utf8_lossy(&text).into_owned())
    };
    let (mut whole, _) = played(&vec![plain(reads(12, &[(9, 6)])); 40])?;
    let bytes = |frames: &[ServerFrame]| serde_json::to_vec(frames).map(|bytes| bytes.len());
    let run = whole.len() / 40;
    let enough = HeldBound {
        frames: 4 * run,
        bytes: 4 * bytes(&whole[..run])?,
    };
    let wanted = recorded_history_with(&whole, false)?;
    assert_eq!(take(&whole, enough)?, wanted, "ten times the bound");
    for little in [
        HeldBound {
            frames: run / 2,
            ..enough
        },
        HeldBound {
            bytes: enough.bytes / 16,
            ..enough
        },
    ] {
        let made = take(&whole, little);
        assert!(
            matches!(made, Err(HistoryPagesError::TooLarge)),
            "{little:?}"
        );
    }
    // The last call prints more than the bound; what comes behind it moves up by one.
    let call = |frame: &ServerFrame| match frame {
        ServerFrame::Event {
            event: Event::ToolCall { call_id, .. },
            ..
        } => Some(call_id.clone()),
        _ => None,
    };
    let at = whole
        .iter()
        .rposition(|frame| call(frame).is_some())
        .ok_or("no call")?;
    let mut printed = whole[at].clone();
    if let ServerFrame::Event { event, .. } = &mut printed {
        *event = Event::ToolOutput {
            call_id: call(&whole[at]).ok_or("no call")?,
            chunk: 0,
            data: "x".repeat(enough.bytes),
            last: true,
        };
    }
    whole.insert(at + 1, printed);
    for frame in &mut whole[at + 1..] {
        if let ServerFrame::Event { seq, .. } = frame {
            *seq = seq.next().ok_or("the last sequence")?;
        }
    }
    assert_eq!(take(&whole, enough)?, wanted, "the text counted");
    Ok(())
}
