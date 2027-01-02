//! CORE-U-099: a run that the gateway ended, not its runtime (GW-I-444, GW-I-461). A runtime that cancels a run answers
//! every open tool call first; the gateway, whose sandbox is gone, can only write the run's end. The next runtime of the
//! task reads that history back: its start closes the calls left open, the person's next message runs, and a start that
//! fails early still records that message and why.
mod support;

use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{PreRunFailure, RunOutcome, Runner, fail_before_run};
use tqa_tools::ToolRegistry;
use tqa_types::{ErrorCode, Event, ServerFrame, ToolStatus};

/// A history that the gateway ended, and the calls it left open, in order.
struct Cut {
    name: &'static str,
    history: Vec<ServerFrame>,
    open: Vec<&'static str>,
}

fn cut(
    name: &'static str,
    so_far: Vec<Event>,
    open: &[&'static str],
) -> Result<Cut, Box<dyn std::error::Error>> {
    let mut events = initial()?;
    events.extend(so_far);
    events.push(Event::RunCancelled {
        run_id: "r-1".parse()?,
        cause: None,
    });
    Ok(Cut {
        name,
        history: history(events)?,
        open: open.to_vec(),
    })
}

fn cuts() -> Result<Vec<Cut>, Box<dyn std::error::Error>> {
    let started = |id: &str| -> Result<Event, Box<dyn std::error::Error>> {
        Ok(Event::ToolStart {
            call_id: id.parse()?,
        })
    };
    Ok(vec![
        cut("before the model answered", vec![], &[])?,
        cut(
            "while the answer streams",
            vec![Event::TextDelta {
                text: "I'll ch".into(),
            }],
            &[],
        )?,
        cut(
            "while the answer streams, a call already in it",
            vec![call("a")?],
            &[],
        )?,
        cut(
            "a call asked for, not started",
            vec![call("a")?, model()],
            &["a"],
        )?,
        cut(
            "a call started",
            vec![call("a")?, model(), started("a")?],
            &["a"],
        )?,
        cut(
            "one call answered, one started, one not",
            vec![
                call("a")?,
                call("b")?,
                call("c")?,
                model(),
                Event::ToolResult {
                    call_id: "a".parse()?,
                    status: ToolStatus::Ok,
                    content: "done".into(),
                    target: None,
                    evidence: None,
                },
                started("b")?,
            ],
            &["b", "c"],
        )?,
    ])
}

/// Runs `message` on `history` with a model that answers once; the frames afterwards and how often the model was asked.
async fn run(
    history: &[ServerFrame],
    message: Option<tqa_core::UserTurn>,
) -> Result<(RunOutcome, Vec<ServerFrame>, usize), Box<dyn std::error::Error>> {
    let mut h = Harness::new(vec![answer()], ToolRegistry::new())?;
    h.sink_with(MemorySink::new(history));
    let outcome = Runner::new(h.deps)?
        .run(
            history,
            message,
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    Ok((outcome, h.sink.frames(), h.provider.requests().len()))
}

/// The calls answered after `from`, each with its status.
fn answered(frames: &[ServerFrame], from: usize) -> Vec<(String, ToolStatus)> {
    frames[from..]
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::ToolResult {
                    call_id, status, ..
                },
                ..
            } => Some((call_id.to_string(), *status)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
// TEST: CORE-U-099
async fn core_u_099_the_next_start_closes_what_the_gateway_left_open() -> TestResult {
    for cut in cuts()? {
        let (outcome, frames, asked) = run(&cut.history, None).await?;
        assert_eq!((outcome, asked), (RunOutcome::Idle, 0), "{}", cut.name);
        let wanted: Vec<_> = cut
            .open
            .iter()
            .map(|id| ((*id).to_owned(), ToolStatus::Interrupted))
            .collect();
        assert_eq!(answered(&frames, cut.history.len()), wanted, "{}", cut.name);
        assert_eq!(&frames[..cut.history.len()], cut.history, "{}", cut.name);
        tqa_context::project(&frames).map_err(|error| format!("{}: {error}", cut.name))?;
    }
    Ok(())
}

#[tokio::test]
// TEST: CORE-U-099
/// The message comes with the start, before anything closed the calls, and again after a start that did.
async fn core_u_099_the_next_message_runs_on_that_history() -> TestResult {
    for cut in cuts()? {
        let (_, closed, _) = run(&cut.history, None).await?;
        for history in [&cut.history, &closed] {
            let (outcome, frames, asked) = run(history, Some(turn())).await?;
            assert_eq!((outcome, asked), (RunOutcome::Completed, 1), "{}", cut.name);
            let said =
                tqa_context::project(&frames).map_err(|error| format!("{}: {error}", cut.name))?;
            assert_eq!(
                said.last().ok_or("no answer")?.text,
                "final answer",
                "{}",
                cut.name
            );
        }
    }
    Ok(())
}

#[tokio::test]
// TEST: CORE-U-099
/// The next start fails before the model is asked (a clone that failed): the message and the reason are recorded, so the
/// page says why. Each case is listed, not only the first that goes wrong.
async fn core_u_099_a_start_that_fails_early_still_says_why() -> TestResult {
    let mut wrong = Vec::new();
    for cut in cuts()? {
        let sink = MemorySink::new(&cut.history);
        let outcome = fail_before_run(
            &sink,
            PreRunFailure {
                history: &cut.history,
                message: Some(turn()),
                code: ErrorCode::EgressDenied,
                reason: "Clone failed: network access was denied",
            },
            &CancellationToken::new(),
        )
        .await;
        let ended = sink.types();
        if !matches!(outcome, Ok(RunOutcome::Failed { .. }))
            || !ended.ends_with(&[
                "message.user".into(),
                "run.started".into(),
                "run.failed".into(),
            ])
        {
            wrong.push(format!("{}: {outcome:?}", cut.name));
            continue;
        }
        if let Err(error) = tqa_context::project(&sink.frames()) {
            wrong.push(format!("{}: its history is refused: {error}", cut.name));
        }
    }
    assert!(wrong.is_empty(), "no reason for the person: {wrong:#?}");
    Ok(())
}

/// The start that fails, with `message` or without, shut down once `cut` events are written; the events and the outcome.
async fn failing_start(
    history: &[ServerFrame],
    message: Option<tqa_core::UserTurn>,
    cut: Option<usize>,
) -> Result<(RunOutcome, MemorySink), Box<dyn std::error::Error>> {
    let shutdown = CancellationToken::new();
    let mut sink = MemorySink::new(history);
    sink.cut = cut.map(|events| (events, shutdown.clone()));
    let input = PreRunFailure {
        history,
        message,
        code: ErrorCode::EgressDenied,
        reason: "Clone failed: network access was denied",
    };
    let outcome = fail_before_run(&sink, input, &shutdown).await?;
    Ok((outcome, sink))
}

#[tokio::test]
// TEST: CORE-U-099
/// The same failing start is shut down after each of the events it writes. The next one goes on from there: the same
/// history as without the shutdown, every call answered once. A message not recorded yet comes again, as the gateway
/// sends one that no run took.
async fn core_u_099_a_shutdown_between_two_of_its_lines_loses_and_repeats_nothing() -> TestResult {
    for cut in cuts()? {
        let (_, whole) = failing_start(&cut.history, Some(turn()), None).await?;
        let whole = whole.events();
        let closes = whole.len() - cut.history.len() - 3;
        assert!(closes >= cut.open.len(), "{}: {closes}", cut.name);
        for written in 1..closes + 3 {
            let name = format!("{}, shut down after {written}", cut.name);
            let (outcome, first) = failing_start(&cut.history, Some(turn()), Some(written)).await?;
            assert_eq!(outcome, RunOutcome::Interrupted, "{name}");
            let so_far = first.frames();
            assert_eq!(so_far.len(), cut.history.len() + written, "{name}");
            let again = (written <= closes).then(turn);
            let (outcome, second) = failing_start(&so_far, again, None).await?;
            assert!(matches!(outcome, RunOutcome::Failed { .. }), "{name}");
            assert_eq!(second.events(), whole, "{name}");
        }
    }
    Ok(())
}

#[tokio::test]
// TEST: CORE-U-099
/// A runtime's first pass has no message. Failing early, it only closes what is open: there is no turn to fail.
async fn core_u_099_a_start_without_a_message_that_fails_only_closes_the_calls() -> TestResult {
    for cut in cuts()? {
        let (outcome, sink) = failing_start(&cut.history, None, None).await?;
        assert_eq!(outcome, RunOutcome::Idle, "{}", cut.name);
        let (_, closed, _) = run(&cut.history, None).await?;
        let events = |frames: &[ServerFrame]| MemorySink::new(frames).events();
        assert_eq!(sink.events(), events(&closed), "{}", cut.name);
    }
    Ok(())
}

/// What a frame is, and the run and step it is written in.
type Placed<'a> = (String, Option<&'a str>, Option<u32>);

fn placed(frame: &ServerFrame) -> Result<Placed<'_>, Box<dyn std::error::Error>> {
    let ServerFrame::Event {
        event,
        run_id,
        step,
        ..
    } = frame
    else {
        return Err("not an event".into());
    };
    let kind = serde_json::to_value(event)?["type"]
        .as_str()
        .ok_or("type")?
        .to_owned();
    Ok((kind, run_id.as_ref().map(tqa_types::RunId::as_str), *step))
}

#[tokio::test]
// TEST: CORE-U-099
/// Line by line: a started call gets its end and its result, both in its own step; the message belongs to no run; the
/// run that failed is the message's own, not the one that was cut.
async fn core_u_099_each_line_stands_in_its_own_run() -> TestResult {
    let cut = cuts()?.pop().ok_or("the mixed case")?;
    let (_, sink) = failing_start(&cut.history, Some(turn()), None).await?;
    let frames = sink.frames();
    let written = frames[cut.history.len()..]
        .iter()
        .map(placed)
        .collect::<Result<Vec<_>, _>>()?;
    let message = cut.history.len() + 4;
    let run = format!("r-{message}");
    let wanted = [
        ("tool.end", Some("r-1"), Some(1)),
        ("tool.result", Some("r-1"), Some(1)),
        ("tool.result", Some("r-1"), Some(1)),
        ("message.user", None, None),
        ("run.started", Some(run.as_str()), None),
        ("run.failed", Some(run.as_str()), None),
    ]
    .map(|(kind, run, step)| (kind.to_owned(), run, step));
    assert_eq!(written, wanted);
    Ok(())
}

/// A message that its runtime had recorded, and whose run it hadn't, at sequence 1 or after an earlier run; and the run
/// the runtime would have started for it.
type Recorded = (Vec<Event>, String);

fn recorded_only() -> Result<[Recorded; 2], Box<dyn std::error::Error>> {
    let message = initial()?.into_iter().next().ok_or("no message")?;
    let mut later = initial()?;
    later.push(Event::RunCancelled {
        run_id: "r-1".parse()?,
        cause: None,
    });
    later.push(message.clone());
    let seq = later.len();
    Ok([(vec![message], "r-1".into()), (later, format!("r-{seq}"))])
}

#[tokio::test]
// TEST: CORE-U-099
/// The gateway gives such a message its run and that run's end: the next start has nothing to do, and the next message
/// runs. The control is the same history without them, whose message the next start would run by itself.
async fn core_u_099_a_recorded_message_given_its_run_and_its_end_starts_nothing() -> TestResult {
    for (events, id) in recorded_only()? {
        let left = history(events.clone())?;
        let (outcome, frames, asked) = run(&left, None).await?;
        assert_eq!((outcome, asked), (RunOutcome::Completed, 1), "{id}");
        assert!(
            matches!(&frames[left.len()], ServerFrame::Event { event: Event::RunStarted { run_id }, .. }
                if run_id.as_str() == id),
            "the run the runtime would use: {:?}",
            frames[left.len()]
        );

        let mut ended = events;
        ended.push(Event::RunStarted {
            run_id: id.parse()?,
        });
        ended.push(Event::RunCancelled {
            run_id: id.parse()?,
            cause: None,
        });
        let ended = history(ended)?;
        let (outcome, frames, asked) = run(&ended, None).await?;
        assert_eq!((outcome, asked), (RunOutcome::Idle, 0), "{id}");
        assert_eq!(frames, ended, "{id}: nothing is written");
        let (outcome, _, asked) = run(&ended, Some(turn())).await?;
        assert_eq!((outcome, asked), (RunOutcome::Completed, 1), "{id}");
    }
    Ok(())
}
