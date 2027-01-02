//! CORE-U-115: what the model reads of the calls that a run's end left open. Every way a run ends against each kind of
//! call, started and never started, read from the next request to the model: a tool's own words of a stop never get
//! there, as the run is over before they come. New words for a new kind of call or end belong in this table.
mod support;

use std::{collections::BTreeMap, error::Error, sync::Arc, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{EventContext, EventSink, RunOutcome, Runner, UserTurn};
use tqa_testkit::{FakeTool, FakeToolReply};
use tqa_tools::{ToolError, ToolName, ToolRegistry};
use tqa_types::{ErrorCode, Event, GitPushFailure, ServerFrame};

const LOOK_FIRST: &str =
    "It may have been done all the same: look first, then decide whether to do it again.";
/// Of a message whose sender has no tool to see whether it arrived.
const SAY_SO: &str =
    "It may have been sent all the same. If you send it again, say that it may be the second time.";
const RETRY: &str = "the sandbox stopped while this tool ran; it may be retried";
const IN_PART: &str = "the sandbox stopped while this command ran; it may have run in part: check before you run it again";
/// Longer than any run here: what waits this long is open when the run ends.
const NEVER_MS: u64 = 3_600_000;

/// How the run ends while its calls are open.
#[derive(Clone, Copy, Debug)]
enum End {
    /// The person's Stop.
    Stop,
    /// The run fails: another call failed for the third time.
    Failed,
    /// The run's time is over.
    Time,
    /// The sandbox stops and the run goes on in the next one.
    Resumed,
    /// The sandbox is gone and the gateway writes the run's end.
    Gone,
}

const ENDS: [End; 5] = [End::Stop, End::Failed, End::Time, End::Resumed, End::Gone];

impl End {
    /// What the runtime says of any call that such an end closes; `None` where the next start closes it.
    const fn reason(self) -> Option<&'static str> {
        match self {
            Self::Stop => Some("stopped: the run was cancelled"),
            Self::Failed => Some("stopped: the run failed"),
            Self::Time => Some("stopped: the run ran out of time"),
            Self::Resumed | Self::Gone => None,
        }
    }
}

/// A kind of call: the name the model calls it by, and, where it does something outside the workspace that can't be seen in
/// the files, what the model reads so that it isn't simply done again.
#[derive(Clone, Copy)]
struct Kind {
    called: &'static str,
    outside: Option<&'static str>,
}

/// A connector's tool and a tool server's have one form of name.
const KINDS: [Kind; 13] = [
    Kind {
        called: "mcp__ledger__book",
        outside: Some(LOOK_FIRST),
    },
    Kind {
        called: "computer",
        outside: Some(LOOK_FIRST),
    },
    // Our own that tell somebody something: a second call has a key of its own, and says it twice. These two can be looked for.
    Kind {
        called: "channel_post",
        outside: Some(LOOK_FIRST),
    },
    Kind {
        called: "start_member",
        outside: Some(LOOK_FIRST),
    },
    // Whether these arrived, no tool shows.
    Kind {
        called: "send_to_task",
        outside: Some(SAY_SO),
    },
    Kind {
        called: "send_to_lead",
        outside: Some(SAY_SO),
    },
    Kind {
        called: "ask_person",
        outside: Some(SAY_SO),
    },
    Kind {
        called: "assign",
        outside: Some(SAY_SO),
    },
    Kind {
        called: "ask_all",
        outside: Some(SAY_SO),
    },
    Kind {
        called: "decide",
        outside: Some(SAY_SO),
    },
    Kind {
        called: "git_push",
        outside: Some(LOOK_FIRST),
    },
    Kind {
        called: "shell",
        outside: None,
    },
    Kind {
        called: "read_file",
        outside: None,
    },
];

/// What the model has to read of a call of `kind` that was under way; `None` where nothing is asked of it.
fn under_way(kind: Kind, end: End) -> Option<String> {
    match (kind.called, end.reason()) {
        // No run has this tool any more; a journal of an older release may still hold a call of it.
        ("git_push", Some(_)) => None,
        ("git_push", None) => Some(ToolError::from(GitPushFailure::OutcomeUnknown).model_message()),
        (called, reason) => Some(match (kind.outside, reason) {
            (Some(words), Some(reason)) => format!("{reason}. {words}"),
            (Some(words), None) => format!("the sandbox stopped while this tool ran. {words}"),
            (None, Some(reason)) => reason.into(),
            (None, None) if called == "shell" => IN_PART.into(),
            (None, None) => RETRY.into(),
        }),
    }
}

fn started_id(kind: Kind) -> String {
    format!("started-{}", kind.called)
}
fn never_id(kind: Kind) -> String {
    format!("never-{}", kind.called)
}

/// A tool for each kind, with `replies` each. They may overlap here, so that one of each is open at the same time.
fn tools(replies: &[FakeToolReply]) -> Result<Vec<Arc<FakeTool>>, Box<dyn Error>> {
    KINDS
        .iter()
        .map(|kind| {
            let mut spec = spec("read_file", true)?;
            spec.name = match kind.called {
                "mcp__ledger__book" => ToolName::mcp("ledger", "book")?,
                builtin => ToolName::new(builtin)?,
            };
            Ok(Arc::new(FakeTool::new(spec, replies.to_vec())))
        })
        .collect()
}

fn catalogue(
    kinds: &[Arc<FakeTool>],
    others: &[Arc<FakeTool>],
) -> Result<ToolRegistry, Box<dyn Error>> {
    let mut registry = registry(others)?;
    for (kind, tool) in KINDS.iter().zip(kinds) {
        if kind.called.starts_with("mcp__") {
            registry.register_mcp(tool.clone())?;
        } else {
            registry.register(tool.clone())?;
        }
    }
    Ok(registry)
}

/// The step's calls: one of each kind, `failing` calls of a tool that fails, then one that waits for all of them, and
/// one more of each kind behind it, which are never started.
fn step(failing: usize) -> tqa_testkit::ProviderReply {
    let mut wanted: Vec<(String, &str)> = Vec::new();
    wanted.extend(KINDS.iter().map(|kind| (started_id(*kind), kind.called)));
    wanted.extend((0..failing).map(|n| (format!("fails-{n}"), "grep")));
    wanted.push(("waits".into(), "write_file"));
    wanted.extend(KINDS.iter().map(|kind| (never_id(*kind), kind.called)));
    let arguments = |id: &str| {
        // One and the same call each time, as only that is counted as a repeat.
        let path = if id.starts_with("fails") { "same" } else { id };
        serde_json::json!({"path": path}).to_string()
    };
    let wanted: Vec<_> = wanted
        .into_iter()
        .map(|(id, name)| (arguments(&id), id, name))
        .collect();
    let wanted: Vec<_> = wanted
        .iter()
        .map(|(arguments, id, name)| (id.as_str(), *name, arguments.as_str()))
        .collect();
    calls(&wanted)
}

fn started(sink: &MemorySink) -> usize {
    sink.events()
        .iter()
        .filter(|event| matches!(event, Event::ToolStart { .. }))
        .count()
}

/// A run that ends by `end` with its calls open; its journal as the next start finds it.
async fn ended(end: End) -> Result<Vec<ServerFrame>, Box<dyn Error>> {
    let failing = if matches!(end, End::Failed) { 3 } else { 0 };
    let kinds = tools(&[output("too late", NEVER_MS)])?;
    let fails = || FakeToolReply {
        delay: Duration::ZERO,
        result: Err(ToolError::Io("no such file".into())),
    };
    let others = [
        fake("grep", true, vec![fails(), fails(), fails()])?,
        fake("write_file", false, vec![])?,
    ];
    let mut h = Harness::new(vec![step(failing)], catalogue(&kinds, &others)?)?;
    h.deps.limits.wall_clock_secs = 60;
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let runner = Runner::new(h.deps)?;
    let run = runner.run(&[], Some(turn()), cancel.clone(), shutdown.clone());
    tokio::pin!(run);
    let all = KINDS.len() + failing;
    let early = until_frame(&mut run, &h.sink, |sink| {
        (started(sink) == all).then_some(())
    })
    .await?;
    if early.is_ok() {
        match end {
            End::Stop => cancel.cancel(),
            End::Resumed | End::Gone => shutdown.cancel(),
            End::Failed | End::Time => {}
        }
    }
    let outcome = match (early, end) {
        (Err(outcome), _) => outcome?,
        (Ok(()), End::Time) => drive(&mut run, &h.clock).await??,
        (Ok(()), _) => tokio::time::timeout(Duration::from_mins(1), &mut run).await??,
    };
    let as_meant = match (end, &outcome) {
        (End::Stop, RunOutcome::Cancelled)
        | (End::Resumed | End::Gone, RunOutcome::Interrupted) => true,
        (End::Failed, RunOutcome::Failed { code, .. }) => *code == ErrorCode::RepeatedFailure,
        (End::Time, RunOutcome::Failed { code, .. }) => *code == ErrorCode::Budget,
        _ => false,
    };
    assert!(as_meant, "{end:?}: {outcome:?}");
    assert_eq!(
        started(&h.sink),
        all,
        "{end:?}: the calls behind never start"
    );
    if matches!(end, End::Gone) {
        let run_id = "r-1".parse()?;
        h.sink
            .emit(
                Event::RunCancelled {
                    run_id,
                    cause: None,
                },
                EventContext {
                    run_id: Some("r-1".parse()?),
                    step: Some(1),
                },
            )
            .await?;
    }
    Ok(h.sink.frames())
}

/// What the next request to the model says of each call, and the calls that the next start made.
async fn read_next(
    history: &[ServerFrame],
    message: Option<UserTurn>,
) -> Result<(BTreeMap<String, String>, Vec<String>), Box<dyn Error>> {
    let kinds = tools(&[output("done now", 0)])?;
    let others = [fake("write_file", false, vec![output("done now", 0)])?];
    let mut h = Harness::new(vec![answer()], catalogue(&kinds, &others)?)?;
    h.sink_with(MemorySink::new(history));
    let outcome = Runner::new(h.deps)?
        .run(
            history,
            message,
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let requests = h.provider.requests();
    let [request] = requests.as_slice() else {
        return Err(format!("{} requests instead of one", requests.len()).into());
    };
    let request = request_value(request);
    let read = request["messages"]
        .as_array()
        .ok_or("messages")?
        .iter()
        .filter_map(|message| {
            let id = message["call_id"].as_str()?;
            let parts = message["content"].as_array()?;
            let text = parts.iter().filter_map(|part| part.as_str()).collect();
            Some((id.to_owned(), text))
        })
        .collect();
    let made = kinds
        .iter()
        .flat_map(|tool| tool.calls())
        .filter_map(|arguments| arguments["path"].as_str().map(str::to_owned))
        .collect();
    Ok((read, made))
}

/// What the model reads of `kind`'s two calls, the one under way at `end` and the one never started, where it is wrong.
fn wrong_words(
    kind: Kind,
    end: End,
    read: &BTreeMap<String, String>,
) -> Result<Vec<String>, Box<dyn Error>> {
    let mut wrong = Vec::new();
    let of = |id: String| read.get(&id).cloned().ok_or(format!("{end:?}: no {id}"));
    let words = of(started_id(kind))?;
    if let Some(wanted) = under_way(kind, end)
        && words != wanted
    {
        wrong.push(format!(
            "{end:?}, {} under way: {words:?} instead of {wanted:?}",
            kind.called
        ));
    }
    // It never went out, so it can't have been done.
    let words = of(never_id(kind))?;
    let right = match (end.reason(), matches!(end, End::Resumed)) {
        (Some(reason), _) => words == reason,
        (None, true) => words == "done now",
        (None, false) => !words.contains("may have been done"),
    };
    if !right {
        wrong.push(format!("{end:?}, {} never started: {words:?}", kind.called));
    }
    Ok(wrong)
}

// TEST: CORE-U-115
#[tokio::test]
async fn core_u_115_the_model_reads_what_became_of_each_open_call() -> TestResult {
    let mut wrong = Vec::new();
    for end in ENDS {
        let history = ended(end).await?;
        let resumed = matches!(end, End::Resumed);
        let (read, made) = read_next(&history, (!resumed).then(turn)).await?;
        for kind in KINDS {
            wrong.extend(wrong_words(kind, end, &read)?);
        }
        // Nothing that was under way is done again by itself; the run that goes on makes the calls behind.
        let wanted: Vec<_> = if resumed {
            KINDS.map(never_id).to_vec()
        } else {
            vec![]
        };
        assert_eq!(made, wanted, "{end:?}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
