//! CORE-U-116: what waits for the journal (a watcher that started) is written by the run itself, after a tool's result,
//! in the run's own sequence; whatever ends the run, before or after, it is in the journal or still waits, never both and
//! never neither; and a run goes on from a journal that holds it in the middle.
mod support;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner};
use tqa_types::{Event, Seq, ServerFrame};

fn started() -> Event {
    Event::WatcherStarted {
        watcher: "w1".into(),
        command: "watch.sh".into(),
    }
}

/// A run of two calls in one step, then its answer.
fn harness(sink: MemorySink) -> Result<Harness, Box<dyn std::error::Error>> {
    let tool = fake("read_file", false, vec![output("a", 0), output("b", 0)])?;
    let two = calls(&[
        ("a", "read_file", r#"{"path":"a"}"#),
        ("b", "read_file", r#"{"path":"b"}"#),
    ]);
    let mut h = Harness::new(vec![two, answer()], registry(&[tool])?)?;
    h.sink_with(sink);
    Ok(h)
}

fn sink(waiting: Vec<Event>) -> Result<MemorySink, Box<dyn std::error::Error>> {
    let sink = MemorySink::new(&[]);
    *sink.notices.lock().map_err(|_| "lock")? = waiting;
    Ok(sink)
}

fn left(sink: &MemorySink) -> Result<Vec<Event>, Box<dyn std::error::Error>> {
    Ok(sink.notices.lock().map_err(|_| "lock")?.clone())
}

fn told(sink: &MemorySink) -> usize {
    let events = sink.events();
    events.iter().filter(|event| **event == started()).count()
}

fn whole(frames: &[ServerFrame]) -> TestResult {
    for (index, frame) in frames.iter().enumerate() {
        let due = Seq::from(u64::try_from(index + 1)?);
        assert!(matches!(frame, ServerFrame::Event { seq, .. } if *seq == due));
    }
    Ok(())
}

// TEST: CORE-U-116
#[tokio::test]
async fn core_u_116_a_run_writes_a_waiting_notice_after_a_tool_s_result() -> TestResult {
    let mut requests = Vec::new();
    for waiting in [vec![], vec![started()]] {
        let h = harness(sink(waiting.clone())?)?;
        let outcome = Runner::new(h.deps)?
            .run(
                &[],
                Some(turn()),
                CancellationToken::new(),
                CancellationToken::new(),
            )
            .await?;
        assert_eq!(outcome, RunOutcome::Completed);
        whole(&h.sink.frames())?;
        assert_closed(&h.sink.frames())?;
        assert_eq!(left(&h.sink)?, vec![]);
        assert_eq!(told(&h.sink), waiting.len());
        if !waiting.is_empty() {
            let types = h.sink.types();
            let at = types.iter().position(|name| name == "watcher.started");
            let first = types.iter().position(|name| name == "tool.result");
            assert_eq!(at, first.map(|first| first + 1), "{types:?}");
        }
        requests.push(
            h.provider
                .requests()
                .iter()
                .map(request_value)
                .collect::<Vec<_>>(),
        );
    }
    // The model reads the same history: the notice is the gateway's and the page's.
    assert_eq!(requests[0], requests[1]);
    Ok(())
}

// TEST: CORE-U-116
#[tokio::test]
async fn core_u_116_wherever_the_run_ends_a_notice_is_written_or_still_waits() -> TestResult {
    // Every event of the run, once, is the last before a Stop, before the sandbox's end, or can't be written.
    let mut cut = 1;
    loop {
        let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
        let mut stopped = sink(vec![started()])?;
        stopped.cut = Some((cut, cancel.clone()));
        let h = harness(stopped)?;
        Runner::new(h.deps)?
            .run(&[], Some(turn()), cancel.clone(), shutdown)
            .await?;
        whole(&h.sink.frames())?;
        assert_eq!(told(&h.sink) + left(&h.sink)?.len(), 1, "Stop after {cut}");

        let shutdown = CancellationToken::new();
        let mut ending = sink(vec![started()])?;
        ending.cut = Some((cut, shutdown.clone()));
        let h = harness(ending)?;
        let outcome = Runner::new(h.deps)?
            .run(&[], Some(turn()), CancellationToken::new(), shutdown)
            .await?;
        assert_eq!(told(&h.sink) + left(&h.sink)?.len(), 1, "end after {cut}");
        if outcome == RunOutcome::Interrupted {
            goes_on(&h.sink, cut).await?;
        }

        let mut full = sink(vec![started()])?;
        full.fail_at = Some(cut);
        let h = harness(full)?;
        let failed = Runner::new(h.deps)?
            .run(
                &[],
                Some(turn()),
                CancellationToken::new(),
                CancellationToken::new(),
            )
            .await;
        whole(&h.sink.frames())?;
        assert_eq!(told(&h.sink) + left(&h.sink)?.len(), 1, "no room at {cut}");
        if failed.is_ok() {
            // Past the run's last event.
            break;
        }
        cut += 1;
    }
    assert!(cut > 15, "the run has {cut} events");
    Ok(())
}

/// The next sandbox's run goes on from the journal `before`, which may hold the notice in the middle, and completes.
async fn goes_on(before: &MemorySink, cut: usize) -> TestResult {
    let history = before.frames();
    let tool = fake("read_file", false, vec![output("a", 0), output("b", 0)])?;
    let two = calls(&[
        ("a", "read_file", r#"{"path":"a"}"#),
        ("b", "read_file", r#"{"path":"b"}"#),
    ]);
    // What the model already said isn't asked again: with the calls journaled the answer is all that is left.
    let asked = history.iter().any(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::ModelCompleted { .. },
                ..
            }
        )
    });
    let script = if asked {
        vec![answer()]
    } else {
        vec![two, answer()]
    };
    let mut h = Harness::new(script, registry(&[tool])?)?;
    let resumed = MemorySink::new(&history);
    *resumed.notices.lock().map_err(|_| "lock")? = left(before)?;
    h.sink_with(resumed);
    let outcome = Runner::new(h.deps)?
        .run(
            &history,
            None,
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(outcome, Ok(RunOutcome::Completed)),
        "after {cut}: {outcome:?}"
    );
    whole(&h.sink.frames())?;
    assert_closed(&h.sink.frames())?;
    assert_eq!(told(&h.sink) + left(&h.sink)?.len(), 1, "after {cut}");
    Ok(())
}
