//! CTX-U-040, CTX-U-041: a history that was cut gives what the whole of it gives, also when the person left out parts of the task
//! or brought them back (ADR-0048). What it can't say it says so ([`needs_the_whole`]), and whoever then reads the journal again
//! page by page, with the choice, holds no more than before.
#[path = "support/by_chance.rs"]
mod by_chance;
use by_chance::*;
use proptest::prelude::*;
use tqa_context::{
    COMPACT_MIN_KEEP_TURNS, HeldBound, HistoryPages, ProjectionError, ResumePoint,
    choice_is_readable, first_message_filed, from_summary, from_summary_with, last_choice,
    needs_the_whole, newest_first, plan_compaction_keeping, project_turn, recorded_history_with,
    resume_point, summarised_through,
};
use tqa_types::{COMPACT_KEEP_TURNS, Event, LeftOutPart, Seq, ServerFrame};

/// More than any journal here.
const ANY: HeldBound = HeldBound {
    frames: usize::MAX,
    bytes: usize::MAX,
};

/// What the person does before a run.
#[derive(Clone, Copy, Debug)]
enum Choice {
    /// Goes on from this run's message: it and all behind it are left out.
    BackTo(usize),
    /// Leaves out so many runs from this one on; the part ends with the last one's end, or right before the next message.
    Without(usize, usize, bool),
    /// Brings everything back, or the last part.
    BringBack(bool),
    /// The same once more.
    Again,
    /// Leaves out this very run, while it goes on: no reader follows that, and the next choice sets it right.
    Inside(usize),
}

/// Plays the runs with what the person chose before each, `early` when a call of the last run is still open then.
fn played_with(runs: &[(Option<(Choice, bool)>, Run)]) -> Fallible<Vec<ServerFrame>> {
    let mut journal = Journal::default();
    let mut begins: Vec<Seq> = Vec::new();
    let mut ends: Vec<Seq> = Vec::new();
    let mut parts: Vec<LeftOutPart> = Vec::new();
    for (choice, run) in runs {
        journal.inside = match choice {
            Some((Choice::Inside(step), _)) => Some(*step),
            _ => None,
        };
        let before = choice.filter(|(choice, _)| !matches!(choice, Choice::Inside(_)));
        if let Some((choice, early)) = before.filter(|_| !begins.is_empty()) {
            if !early {
                journal.close()?;
            }
            let last = Seq::from(journal.next()).previous().ok_or("no event")?;
            choose(&mut parts, choice, (&begins, &ends), last);
            let event = Event::HistoryLeftOut {
                parts: parts.clone(),
            };
            journal.add(None, None, event);
        }
        begins.push(journal.play(run)?);
        ends.push(Seq::from(journal.next()).previous().ok_or("no event")?);
    }
    Ok(journal.frames)
}
fn choose(
    parts: &mut Vec<LeftOutPart>,
    choice: Choice,
    (begins, ends): (&[Seq], &[Seq]),
    last: Seq,
) {
    let part = match choice {
        Choice::BringBack(all) => {
            parts.truncate(if all {
                0
            } else {
                parts.len().saturating_sub(1)
            });
            return;
        }
        Choice::Again | Choice::Inside(_) => return,
        Choice::BackTo(run) => LeftOutPart {
            from: begins[run % begins.len()],
            through: last,
        },
        Choice::Without(run, count, end) => {
            let first = run % begins.len();
            let until = (first + count).min(begins.len() - 1);
            let next = begins.get(until + 1).and_then(|next| next.previous());
            LeftOutPart {
                from: begins[first],
                through: if end {
                    ends[until]
                } else {
                    next.unwrap_or(last)
                },
            }
        }
    };
    parts.retain(|other| other.through < part.from || part.through < other.from);
    parts.push(part);
    parts.sort_unstable_by_key(|part| part.from);
}

/// Every choice in a journal, the last one in force.
fn chosen(whole: &[ServerFrame]) -> Vec<Vec<LeftOutPart>> {
    let choices = whole.iter().filter_map(|frame| match frame {
        ServerFrame::Event {
            event: Event::HistoryLeftOut { parts },
            ..
        } => Some(parts.clone()),
        _ => None,
    });
    choices.collect()
}

/// Asks of both what the runtime asks of a history.
fn like(cut: &[ServerFrame], whole: &[ServerFrame]) -> Result<(), String> {
    let equal = |what: &str, holds: bool| holds.then_some(()).ok_or(format!("{what} differs"));
    // In the middle of a step there is no request to be made, of the whole neither.
    equal(
        "the choice",
        choice_is_readable(cut) == choice_is_readable(whole),
    )?;
    equal("the last choice", last_choice(cut) == last_choice(whole))?;
    let asked = project_turn(whole);
    let got = project_turn(cut);
    if got != asked {
        return Err(format!("what the model gets differs:\n{got:?}\n{asked:?}"));
    }
    let point = resume_point(whole);
    equal("where it goes on", resume_point(cut) == point)?;
    if let Ok(ResumePoint::Idle { dangling }) = point {
        // Whoever closes a call reads its events.
        let called = |id| {
            let holds =
                |event: &Event| matches!(event, Event::ToolCall { call_id, .. } if call_id == id);
            cut.iter()
                .any(|frame| matches!(frame, ServerFrame::Event { event, .. } if holds(event)))
        };
        equal("a call that is to be closed", dangling.iter().all(called))?;
    }
    if choice_is_readable(whole) != Ok(true) {
        // Nothing is sent of it, and nobody asks more.
        return Ok(());
    }
    equal(
        "whether the first message is filed",
        first_message_filed(cut) == first_message_filed(whole),
    )?;
    equal(
        "where the summary ends",
        summarised_through(cut) == summarised_through(whole),
    )?;
    for keep in COMPACT_MIN_KEEP_TURNS..=COMPACT_KEEP_TURNS {
        let plans = [cut, whole].map(|frames| plan_compaction_keeping(frames, keep));
        equal("the next summary", plans[0] == plans[1])?;
    }
    for route in ["route-0", "route-1", "route-2"] {
        let counted = [cut, whole].map(|frames| counts(newest_first(frames), route));
        equal("what was counted", counted[0] == counted[1])?;
    }
    let kinds: [fn(&Event) -> bool; 2] = [
        |event| matches!(event, Event::EnvironmentChanged { .. }),
        |event| matches!(event, Event::WorkspaceClone { .. }),
    ];
    for wanted in kinds {
        let found = [cut, whole].map(|frames| {
            newest_first(frames)
                .find(|frame| matches!(frame, ServerFrame::Event { event, .. } if wanted(event)))
        });
        equal("the environment or the set-up", found[0] == found[1])?;
    }
    Ok(())
}

/// The journal read again page by page by one who knows its choices, and the most frames that stood in memory.
fn read_again(whole: &[ServerFrame], page: usize) -> (Vec<ServerFrame>, usize) {
    let choices = chosen(whole);
    let (mut held, mut most) = (Vec::new(), 0);
    for frames in whole.chunks(page) {
        held.extend_from_slice(frames);
        most = most.max(held.len());
        held = from_summary_with(&held, Some(&choices)).unwrap_or(held);
    }
    (held, most)
}

/// What stands in a cut, for a failure's words.
fn outline(cut: &[ServerFrame]) -> String {
    let gone = cut.iter().filter_map(|frame| match frame {
        ServerFrame::Event {
            event: Event::HistoryHead(head),
            ..
        } => Some(format!("{head:?}")),
        ServerFrame::Event {
            event: Event::PutAway(away),
            ..
        } => Some(format!("{away:?}")),
        ServerFrame::Event {
            event: Event::HistoryLeftOut { parts },
            seq,
            ..
        } => Some(format!("{seq}: {parts:?}")),
        _ => None,
    });
    gone.collect::<Vec<_>>().join("\n")
}

fn any_choice() -> impl Strategy<Value = (Choice, bool)> {
    let choice = prop_oneof![
        4 => (0_usize..8).prop_map(Choice::BackTo),
        3 => (0_usize..8, 0_usize..3, any::<bool>()).prop_map(|(run, count, end)| Choice::Without(run, count, end)),
        2 => any::<bool>().prop_map(Choice::BringBack),
        1 => Just(Choice::Again),
        1 => (0_usize..12).prop_map(Choice::Inside),
    ];
    (choice, any::<bool>())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    // TEST: CTX-U-040
    /// Wherever a journal can end and whatever was chosen before: a cut that goes on gives what the whole gives, or says that it
    /// needs the whole; and the one read again gives it always.
    #[test]
    fn ctx_u_040_a_cut_history_with_choices_gives_what_the_whole_gives(
        runs in prop::collection::vec((prop::option::weighted(0.45, any_choice()), any_run()), 2..8),
        places in prop::collection::vec(any::<prop::sample::Index>(), 8),
        page in 1_usize..60,
    ) {
        let whole = played_with(&runs).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let mut ends: Vec<usize> = places.iter().map(|place| place.index(whole.len()) + 1).collect();
        ends.push(whole.len());
        ends.sort_unstable();
        let mut cut: Vec<ServerFrame> = Vec::new();
        let mut since = 0;
        for end in ends {
            let whole = &whole[..end];
            let fail = |what: String| TestCaseError::fail(format!("{what}\nat {end}"));
            cut.extend_from_slice(&whole[since..]);
            since = end;
            let (again, _) = read_again(whole, page);
            like(&again, whole).map_err(|what| fail(format!("read again: {}\n{what}", outline(&again))))?;
            if needs_the_whole(&cut).map_err(|error| fail(error.to_string()))? {
                prop_assert!(project_turn(&cut).is_err());
                cut = again;
            }
            like(&cut, whole).map_err(|what| fail(format!("gone on: {what}")))?;
            cut = from_summary(&cut).unwrap_or(cut);
            like(&cut, whole).map_err(|what| fail(format!("cut again: {what}")))?;
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    // TEST: CTX-U-042
    /// The history file made page by page is the one made from the whole of the journal, byte for byte, whatever was left out.
    #[test]
    fn ctx_u_042_the_file_of_a_task_with_choices_is_the_same_page_by_page(
        runs in prop::collection::vec((prop::option::weighted(0.45, any_choice()), any_run()), 2..8),
        page in 1_usize..60,
        first_message in any::<bool>(),
    ) {
        let whole = played_with(&runs).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let mut pages = HistoryPages::new(Vec::new(), first_message, chosen(&whole), ANY);
        let made = whole
            .chunks(page)
            .try_for_each(|frames| pages.take(frames.to_vec()))
            .and_then(|()| pages.finish());
        match recorded_history_with(&whole, first_message) {
            Ok(wanted) => {
                let through = made.map_err(|error| TestCaseError::fail(error.to_string()))?;
                prop_assert_eq!(through, summarised_through(&whole));
                let made = String::from_utf8_lossy(&pages.into_inner()).into_owned();
                prop_assert_eq!(made, wanted);
            }
            // The choice can't be followed: the run that asks for the file ends before it does.
            Err(_) => prop_assert!(choice_is_readable(&whole) == Ok(false)),
        }
    }
}

/// `count` runs, each with its summary, then for each of `choice` a short one.
fn long_task(count: usize, choice: &[Choice]) -> Fallible<Vec<ServerFrame>> {
    let run = Run {
        before: Before::Nothing,
        long: false,
        files: false,
        steps: reads(12, &[(9, 6)]),
        unfiled: false,
        twin: None,
        end: End::Answered,
    };
    // Without a summary of its own, or what is left of the part would lie before the beginning.
    let short = Run {
        steps: reads(2, &[]),
        ..run.clone()
    };
    let mut runs = vec![(None, run); count];
    runs.extend(
        choice
            .iter()
            .map(|choice| (Some((*choice, false)), short.clone())),
    );
    played_with(&runs)
}

// TEST: CTX-U-041
/// Back to the third message of a task ten times as long, and all of it brought back: whoever reads it again holds no more, and
/// what stays is small.
#[test]
fn ctx_u_041_going_far_back_takes_no_more_memory_in_a_longer_task() -> TestResult {
    let far = [Choice::BackTo(2)];
    let back = [Choice::BackTo(2), Choice::BringBack(true)];
    for choice in [&far[..], &back[..]] {
        let read = |count| -> Fallible<(usize, usize, usize)> {
            let whole = long_task(count, choice)?;
            // One by one, so that no page's end decides.
            let (cut, most) = read_again(&whole, 1);
            like(&cut, &whole)?;
            let summaries = cut.iter().map(|frame| match frame {
                ServerFrame::Event {
                    event: Event::PutAway(away),
                    ..
                } => away.summaries.len(),
                _ => 0,
            });
            Ok((cut.len(), most, summaries.sum::<usize>()))
        };
        let (short, long) = (read(8)?, read(80)?);
        assert!(short.0 > 0, "control");
        assert!(
            long.0 <= short.0 && long.1 <= short.1 && long.2 <= short.2,
            "{choice:?}: {short:?} frames, then {long:?}"
        );
    }
    Ok(())
}

// TEST: CTX-U-041
/// A cut that lacks what a choice needs says so, and nothing is sent of it: a part of what is gone, and all of it brought back.
#[test]
fn ctx_u_041_a_choice_that_reaches_behind_the_beginning_needs_the_whole() -> TestResult {
    let plain = long_task(8, &[])?;
    let first = from_summary(&plain).ok_or("it wasn't cut")?;
    for choice in [
        &[Choice::BackTo(2)][..],
        &[Choice::BackTo(7), Choice::BringBack(true)],
    ] {
        let whole = long_task(8, choice)?;
        let mut cut = first.clone();
        let mut asked = false;
        for frame in &whole[plain.len()..] {
            cut.push(frame.clone());
            if needs_the_whole(&cut)? {
                assert!(matches!(
                    project_turn(&cut),
                    Err(ProjectionError::NotAlone { .. })
                ));
                asked = true;
                break;
            }
            cut = from_summary(&cut).unwrap_or(cut);
        }
        assert!(asked, "{choice:?}");
        like(&read_again(&whole, 20).0, &whole)?;
    }
    Ok(())
}

// TEST: CTX-U-041
/// Two summaries that end alike, with a choice between them: the older one counts, as when nothing was ever left out
/// (CTX-U-038), in the whole and in every cut.
#[test]
fn ctx_u_041_of_two_that_end_alike_the_older_one_counts() -> TestResult {
    let whole = long_task(3, &[])?;
    let through = summarised_through(&whole).ok_or("no summary")?;
    let mut journal = Journal {
        frames: whole,
        ..Journal::default()
    };
    let short = Run {
        before: Before::Nothing,
        long: false,
        files: false,
        steps: reads(2, &[]),
        unfiled: false,
        twin: None,
        end: End::Answered,
    };
    let from = journal.play(&short)?;
    let part = LeftOutPart {
        from,
        through: Seq::from(journal.next()).previous().ok_or("no event")?,
    };
    let parts = vec![part];
    journal.add(None, None, Event::HistoryLeftOut { parts });
    journal.play(&Run {
        twin: Some((2, true)),
        ..short
    })?;
    let whole = journal.frames;
    assert_eq!(summarised_through(&whole), Some(through), "control");
    let twins = whole.iter().filter(|frame| {
        matches!(frame, ServerFrame::Event { event: Event::Compaction { through_seq, .. }, .. } if *through_seq == through)
    });
    assert_eq!(twins.count(), 2, "control: both end there");
    let (again, _) = read_again(&whole, 1);
    for frames in [
        &whole,
        &from_summary(&whole).ok_or("it wasn't cut")?,
        &again,
    ] {
        like(frames, &whole)?;
        let told = project_turn(frames)?.messages;
        let newer = told
            .iter()
            .any(|message| message.text.contains("what nobody may be told"));
        assert!(!newer, "the newer one counts");
    }
    Ok(())
}

// TEST: CTX-U-041
/// The same turns left out in two pieces and in one: a summary made for the one counts for the other. A cut that holds neither
/// can't tell whether anything lies between the pieces, so it asks for the whole and never counts an older one in silence.
#[test]
fn ctx_u_041_a_cut_says_when_it_cannot_tell_two_choices_apart() -> TestResult {
    let run = |steps, end| Run {
        before: Before::Nothing,
        long: false,
        files: false,
        steps,
        unfiled: false,
        twin: None,
        end,
    };
    let mut journal = Journal::default();
    let last = |journal: &Journal| Seq::from(journal.next()).previous().ok_or("no event");
    journal.play(&run(reads(2, &[]), End::Answered))?;
    // Its last call is answered behind its end: that event is no turn, and lies between the pieces.
    let first = journal.play(&run(reads(2, &[]), End::Cut))?;
    let first_end = last(&journal)?;
    let second = journal.play(&run(reads(2, &[]), End::Answered))?;
    let second_end = last(&journal)?;
    let part = |from, through| LeftOutPart { from, through };
    let one = vec![part(first, second_end)];
    let two = vec![part(first, first_end), part(second, second_end)];
    let choose = |journal: &mut Journal, parts: &Vec<LeftOutPart>| {
        let parts = parts.clone();
        journal.add(None, None, Event::HistoryLeftOut { parts });
    };
    choose(&mut journal, &one);
    journal.play(&run(reads(12, &[(9, 6)]), End::Answered))?;
    journal.play(&run(reads(12, &[(9, 6)]), End::Answered))?;
    let mut cut = from_summary(&journal.frames).ok_or("it wasn't cut")?;
    let since = journal.frames.len();
    choose(&mut journal, &two);
    journal.play(&run(reads(12, &[(9, 6)]), End::Answered))?;
    choose(&mut journal, &one);
    let whole = journal.frames;
    cut.extend_from_slice(&whole[since..]);
    let made = whole.iter().rev().find_map(|frame| match frame {
        ServerFrame::Event {
            event: Event::Compaction { through_seq, .. },
            ..
        } => Some(*through_seq),
        _ => None,
    });
    assert_eq!(
        summarised_through(&whole),
        made,
        "control: made for the two pieces, it counts"
    );
    assert!(needs_the_whole(&cut)?);
    like(&read_again(&whole, 7).0, &whole)?;
    Ok(())
}
