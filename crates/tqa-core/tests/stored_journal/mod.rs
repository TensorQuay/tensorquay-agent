//! A task's stored journal for the cases of its history file, and a run on it.
#![allow(dead_code, reason = "each file of tests takes what it needs")]
use crate::support::*;
use async_trait::async_trait;
use serde_json::json;
use std::{
    error::Error,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tqa_context::plan_compaction_keeping;
use tqa_core::{Choice, HistoryFiler, HistorySource, RunOutcome, Runner, SinkError, UserTurn};
use tqa_llm::ContentPart;
use tqa_tools::ToolRegistry;
use tqa_types::{
    COMPACTION_VERSION, CompactionSource, ErrorCode, Event, FinishReason as WireFinish, Seq,
    ServerFrame, ToolStatus,
};

pub type Fallible<T> = Result<T, Box<dyn Error>>;

pub const HISTORY: &str = ".tqa/conversation/history.md";
pub const SEARCH: &str = "search it (grep, then read_file)";
pub const NOT_YET: &str = "isn't there yet";

/// `runs` runs of twelve steps, each summed up before its ninth. No summary could write the file.
pub fn journal(runs: usize, first: &str) -> Fallible<Vec<ServerFrame>> {
    journal_of(runs, 12, first)
}

/// `runs` runs of `steps` steps; one that comes to a ninth is summed up before it.
pub fn journal_of(runs: usize, steps: u32, first: &str) -> Fallible<Vec<ServerFrame>> {
    let mut events: Vec<Event> = Vec::new();
    for number in 1..=runs {
        let run_id: tqa_types::RunId = format!("r-{}", events.len() + 1).parse()?;
        events.push(Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: if number == 1 {
                first.to_owned()
            } else {
                format!("request {number}")
            },
            attachments: vec![],
        });
        events.push(Event::RunStarted {
            run_id: run_id.clone(),
        });
        for step in 1..=steps {
            if step == 9 {
                let plan = plan_compaction_keeping(&history(events.clone())?, 6)?
                    .ok_or("nothing to fold")?;
                events.push(Event::Compaction {
                    through_seq: plan.through_seq,
                    source: CompactionSource::Fallback,
                    version: COMPACTION_VERSION,
                    first_message_filed: plan.files_first_message(),
                    summary: plan.fallback,
                });
            }
            let call_id: tqa_types::ToolCallId = format!("{run_id}-{step}").parse()?;
            events.extend([
                Event::StepStarted { step, attempt: 1 },
                Event::ToolCall {
                    call_id: call_id.clone(),
                    name: "read_file".into(),
                    arguments: json!({"path": format!("{number}/{step}.md")}),
                },
                Event::ModelCompleted {
                    step,
                    attempt: 1,
                    finish_reason: WireFinish::ToolCalls,
                },
                Event::ToolResult {
                    call_id,
                    status: ToolStatus::Ok,
                    content: format!("line {step} of {number} {}", "r".repeat(1500)),
                    target: None,
                    evidence: None,
                },
                Event::StepCompleted {
                    step,
                    duration_ms: 0,
                },
            ]);
        }
        events.push(Event::RunCompleted { run_id });
    }
    history(events)
}

/// The stored journal, 20 events a page. Each page needs a permit; `asked` has the places it was asked from.
pub struct Stored {
    pub frames: Mutex<Vec<ServerFrame>>,
    pub gate: Semaphore,
    pub asked: Mutex<Vec<Seq>>,
    /// So many pages from now on aren't answered.
    pub away: AtomicUsize,
    /// The keeper says every choice it has stored, and it has stored the events up to here.
    pub knows: Mutex<Option<Seq>>,
}
impl Stored {
    pub fn new(frames: Vec<ServerFrame>, pages: usize) -> Arc<Self> {
        Arc::new(Self {
            frames: Mutex::new(frames),
            gate: Semaphore::new(pages),
            asked: Mutex::new(Vec::new()),
            away: AtomicUsize::new(0),
            knows: Mutex::new(None),
        })
    }
    /// Until every permit is used: the next page isn't answered.
    pub async fn used_up(&self) {
        while self.gate.available_permits() > 0 {
            tokio::task::yield_now().await;
        }
    }
    /// How often the journal was begun from its first event.
    pub fn begun(&self) -> usize {
        self.asked.lock().map_or(0, |asked| {
            asked.iter().filter(|after| **after == Seq::ZERO).count()
        })
    }
}
pub const OPEN: usize = 10_000;
#[async_trait]
impl HistorySource for Stored {
    async fn page(&self, after: Seq) -> Result<Vec<ServerFrame>, SinkError> {
        let failed = || SinkError {
            code: ErrorCode::Internal,
        };
        self.asked.lock().map_err(|_| failed())?.push(after);
        let away = |left: usize| left.checked_sub(1);
        if self
            .away
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, away)
            .is_ok()
        {
            return Err(failed());
        }
        self.gate.acquire().await.map_err(|_| failed())?.forget();
        let frames = self.frames.lock().map_err(|_| failed())?;
        let behind =
            |frame: &&ServerFrame| matches!(frame, ServerFrame::Event { seq, .. } if *seq > after);
        Ok(frames.iter().filter(behind).take(20).cloned().collect())
    }
    async fn choices(&self, last: Seq) -> Result<Option<Vec<Choice>>, SinkError> {
        let failed = || SinkError {
            code: ErrorCode::Internal,
        };
        let Some(stored) = *self.knows.lock().map_err(|_| failed())? else {
            return Ok(None);
        };
        let frames = self.frames.lock().map_err(|_| failed())?;
        let choices = frames.iter().filter_map(|frame| match frame {
            ServerFrame::Event {
                seq,
                event: Event::HistoryLeftOut { parts },
                ..
            } if *seq <= last.min(stored) => Some((*seq, parts.clone())),
            _ => None,
        });
        Ok(Some(choices.collect()))
    }
}

/// A run with a new message on `frames`, in `workspace`; the first request's text.
pub async fn run(
    frames: &[ServerFrame],
    filer: &Arc<HistoryFiler>,
    workspace: &Path,
) -> Fallible<String> {
    run_in(None, frames, filer, workspace).await
}

/// The same with a model whose window has `window` tokens.
pub async fn run_in(
    window: Option<u32>,
    frames: &[ServerFrame],
    filer: &Arc<HistoryFiler>,
    workspace: &Path,
) -> Fallible<String> {
    let mut h = Harness::new(vec![answer()], ToolRegistry::new())?;
    if window.is_some() {
        h.deps.route.context_window = window;
        h.deps.route.max_output = Some(1024);
        h.deps.limits.max_output_tokens = 1_000_000;
    }
    h.sink_with(MemorySink::new(frames));
    h.deps.filer = Some(filer.clone());
    h.deps.spill_dir = workspace.join(".tqa/conversation/spill");
    let provider = h.provider.clone();
    let outcome = Runner::new(h.deps)?
        .run(
            frames,
            Some(said("what did I ask first?")),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let requests = provider.requests();
    Ok(requests[0]
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(format!("{text}\n")),
            _ => None,
        })
        .collect())
}

/// A person's message.
pub fn said(text: &str) -> UserTurn {
    UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: text.into(),
        attachments: vec![],
    }
}

/// Five runs of seven steps, and no summary.
pub fn turns_without_a_summary() -> Fallible<Vec<ServerFrame>> {
    let mut events = Vec::new();
    for frame in journal_of(5, 7, "request 1")? {
        if let ServerFrame::Event { event, .. } = frame {
            events.push(event);
        }
    }
    history(events)
}

/// A run with a new message on `frames` whose window is so small that it is summed up first; the events it journaled.
pub async fn summed_up(
    frames: &[ServerFrame],
    filer: &Arc<HistoryFiler>,
    workspace: &Path,
) -> Fallible<Vec<Event>> {
    let mut h = Harness::new((0..4).map(|_| answer()).collect(), ToolRegistry::new())?;
    h.deps.route.context_window = Some(8192);
    h.deps.route.max_output = Some(1024);
    h.deps.limits.max_output_tokens = 1_000_000;
    h.sink_with(MemorySink::new(frames));
    h.deps.filer = Some(filer.clone());
    h.deps.spill_dir = workspace.join(".tqa/conversation/spill");
    let sink = h.sink.clone();
    let outcome = Runner::new(h.deps)?
        .run(
            frames,
            Some(said("and now?")),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    Ok(sink.events().split_off(frames.len()))
}

/// `whole` with these paths in each of its summaries, as runs journal them.
pub fn with_paths(mut whole: Vec<ServerFrame>, paths: &[&str]) -> Vec<ServerFrame> {
    for frame in &mut whole {
        if let ServerFrame::Event {
            event: Event::Compaction { summary, .. },
            ..
        } = frame
        {
            summary.key_paths = paths.iter().map(ToString::to_string).collect();
        }
    }
    whole
}
