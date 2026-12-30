//! CORE-U-113: a run on a history that begins at its last summary does what one on the whole of it does: the same requests and
//! the same events after it. What a run counts, it counts from its own events, and those are all there.
mod support;
use serde_json::json;
use std::error::Error;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_context::{
    Filed, from_summary, plan_compaction_keeping, recorded_history, summarised_through,
    write_history_as,
};
use tqa_core::{Runner, UserTurn};
use tqa_llm::CompletionRequest;
use tqa_tools::ToolRegistry;
use tqa_types::{
    COMPACTION_VERSION, CompactionSource, Event, FinishReason as WireFinish, RunId, Seq,
    ServerFrame, ToolStatus,
};

type Fallible<T> = Result<T, Box<dyn Error>>;

/// One step that reads: what its request was counted at, and how its call ended.
#[derive(Clone, Copy)]
struct Step {
    counted: Option<Counted>,
    ended: ToolStatus,
}
const READ: Step = Step {
    counted: None,
    ended: ToolStatus::Ok,
};
/// A request's real count, for an estimate of 1,000, on a route; so much of it for `images` images.
#[derive(Clone, Copy)]
struct Counted {
    tokens: u64,
    route: &'static str,
    images: u64,
}
const fn at(tokens: u64, route: &'static str, images: u64) -> Step {
    Step {
        counted: Some(Counted {
            tokens,
            route,
            images,
        }),
        ended: ToolStatus::Ok,
    }
}

#[derive(Default)]
struct Journal(Vec<ServerFrame>);
impl Journal {
    fn add(&mut self, at: Option<(&RunId, u32)>, event: Event) {
        self.0.push(ServerFrame::Event {
            seq: Seq::from(self.0.len() as u64 + 1),
            run_id: at.map(|(run, _)| run.clone()),
            step: at.map(|(_, step)| step).filter(|step| *step > 0),
            ts: "2026-12-27T00:00:00Z".into(),
            event,
        });
    }
    /// A run of `steps`, summed up before its step `summary`; still open, or ended.
    fn run(&mut self, steps: &[Step], summary: Option<usize>, ended: bool) -> Fallible<RunId> {
        let run: RunId = format!("r-{}", self.0.len() + 1).parse()?;
        let message = Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: format!("request {run}"),
            attachments: vec![],
        };
        self.add(None, message);
        let started = Event::RunStarted {
            run_id: run.clone(),
        };
        self.add(Some((&run, 0)), started);
        for (number, step) in (1_u32..).zip(steps) {
            if summary == Some(usize::try_from(number)?) {
                self.summed_up((&run, number - 1))?;
            }
            self.step((&run, number), *step)?;
        }
        if ended {
            let ended = Event::RunCompleted {
                run_id: run.clone(),
            };
            self.add(Some((&run, 0)), ended);
        }
        Ok(run)
    }
    fn summed_up(&mut self, at: (&RunId, u32)) -> TestResult {
        let plan = plan_compaction_keeping(&self.0, 6)?.ok_or("nothing to fold")?;
        let event = Event::Compaction {
            through_seq: plan.through_seq,
            source: CompactionSource::Fallback,
            version: COMPACTION_VERSION,
            first_message_filed: plan.files_first_message(),
            summary: plan.fallback,
        };
        self.add(Some(at), event);
        Ok(())
    }
    fn step(&mut self, (run, step): (&RunId, u32), how: Step) -> TestResult {
        let call_id: tqa_types::ToolCallId = format!("{run}-{step}").parse()?;
        let at = Some((run, step));
        self.add(at, Event::StepStarted { step, attempt: 1 });
        let call = Event::ToolCall {
            call_id: call_id.clone(),
            name: "read_file".into(),
            arguments: json!({"path": "same.md"}),
        };
        self.add(at, call);
        if let Some(counted) = how.counted {
            let usage = Event::Usage {
                prompt_tokens: counted.tokens,
                completion_tokens: 40,
                cached_tokens: None,
                reasoning_tokens: None,
                estimated: false,
                estimated_input: Some(1000),
                estimated_images: Some(counted.images),
                estimated_route: Some(counted.route.into()),
            };
            self.add(at, usage);
        }
        let completed = Event::ModelCompleted {
            step,
            attempt: 1,
            finish_reason: WireFinish::ToolCalls,
        };
        self.add(at, completed);
        let result = Event::ToolResult {
            call_id,
            status: how.ended,
            content: format!("{step} {}", "r".repeat(1500)),
            target: None,
            evidence: None,
        };
        self.add(at, result);
        let completed = Event::StepCompleted {
            step,
            duration_ms: 0,
        };
        self.add(at, completed);
        Ok(())
    }
}

/// What a run on `memory` of `whole` sent to the model, and what it journaled.
async fn done(
    (memory, whole): (&[ServerFrame], &[ServerFrame]),
    message: Option<&str>,
    limits: impl FnOnce(&mut Harness),
) -> Fallible<(Vec<CompletionRequest>, Vec<Event>)> {
    let mut h = Harness::new(vec![answer(), answer(), answer()], ToolRegistry::new())?;
    h.sink_with(MemorySink::new(whole));
    limits(&mut h);
    // The history file is there for both: only the whole could make it (CORE-E-051 has the other case).
    let filed = Filed {
        through: summarised_through(whole).ok_or("no summary")?,
        first_message: false,
        choice: None,
    };
    let folder = h.deps.spill_dir.parent().ok_or("no folder")?;
    write_history_as(folder, &recorded_history(whole)?, false, filed)?;
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let turn = message.map(|text| UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    });
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let _outcome = Runner::new(h.deps)?
        .run(memory, turn, cancel, shutdown)
        .await?;
    let events = sink.events().split_off(whole.len());
    Ok((provider.requests(), events))
}

/// Both ways, and both the same.
async fn same(
    whole: &[ServerFrame],
    message: Option<&str>,
    limits: impl Fn(&mut Harness),
) -> Fallible<(Vec<CompletionRequest>, Vec<Event>)> {
    let cut = from_summary(whole).ok_or("it wasn't cut")?;
    assert!(cut.len() * 2 < whole.len(), "control: most of it is gone");
    let from_whole = done((whole, whole), message, &limits).await?;
    let from_cut = done((&cut, whole), message, &limits).await?;
    if from_cut.1 != from_whole.1 || from_cut.0 != from_whole.0 {
        let kinds = |events: &[Event]| -> Vec<String> {
            let kind = |event: &Event| format!("{event:?}").chars().take(24).collect();
            events.iter().map(kind).collect()
        };
        let (cut, whole) = (kinds(&from_cut.1), kinds(&from_whole.1));
        return Err(format!("the cut did {cut:?}, the whole {whole:?}").into());
    }
    Ok(from_whole)
}

// TEST: CORE-U-113
/// An open run, summed up in its middle, goes on after a restart: its steps, its output and its call's failures are counted from
/// its first event.
#[tokio::test]
async fn core_u_113_an_open_run_keeps_its_counts() -> TestResult {
    let failed = Step {
        ended: ToolStatus::Error,
        ..READ
    };
    let counted = at(900, "test", 0);
    for (what, last, (most_steps, most_output)) in [
        ("steps", READ, (11, 1_000_000)),
        ("output", counted, (100, 400)),
        ("failures", failed, (100, 1_000_000)),
    ] {
        let mut journal = Journal::default();
        for _ in 0..3 {
            journal.run(&[READ; 12], Some(9), true)?;
        }
        let mut steps = [READ; 11];
        steps[9..].fill(last);
        if what == "output" {
            steps.fill(last);
        }
        journal.run(&steps, Some(9), false)?;
        let (requests, events) = same(&journal.0, None, |h| {
            h.deps.limits.max_steps = most_steps;
            h.deps.limits.max_output_tokens = most_output;
        })
        .await?;
        let stopped = events
            .iter()
            .any(|event| matches!(event, Event::RunFailed { .. }));
        assert_eq!(stopped, what != "failures", "control, {what}: {events:?}");
        assert_eq!(requests.is_empty(), stopped, "control, {what}");
    }
    Ok(())
}

// TEST: CORE-U-113
/// What the model counted lies before the beginning, and by it the next message's request needs a summary first: the newest count;
/// one behind it that was zero; one with images, which may read low, so that the newest without any is taken as well; and one of
/// this route from before the task was on another.
#[tokio::test]
async fn core_u_113_the_counts_lie_before_the_beginning() -> TestResult {
    let dense = at(3500, "test", 0);
    for (what, last) in [
        ("the newest", &[][..]),
        ("a zero count last", &[at(0, "test", 0)][..]),
        (
            "images last",
            &[at(1600, "test", 1600), at(1700, "test", 1600)][..],
        ),
        ("another route last", &[at(1000, "other", 0)][..]),
        (
            "another route and images",
            &[
                at(1700, "test", 1600),
                at(1000, "other", 0),
                at(0, "other", 0),
            ][..],
        ),
    ] {
        let mut steps = [dense; 12];
        steps[12 - last.len()..].copy_from_slice(last);
        let mut journal = Journal::default();
        journal.run(&steps, Some(9), true)?;
        for _ in 0..3 {
            journal.run(&[READ; 12], Some(9), true)?;
        }
        let limits = |h: &mut Harness| {
            h.deps.route.context_window = Some(16_384);
            h.deps.route.max_output = Some(1024);
            h.deps.limits.max_output_tokens = 1_000_000;
        };
        let (_, events) = same(&journal.0, Some("and now?"), limits)
            .await
            .map_err(|error| format!("{what}: {error}"))?;
        let summaries = events
            .iter()
            .filter(|event| matches!(event, Event::Compaction { .. }))
            .count();
        assert_eq!(summaries, 1, "control, {what}: its count calls for one");
    }
    Ok(())
}
