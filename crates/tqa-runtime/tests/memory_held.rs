//! RT-I-116 (measured on 26 Dec 2026: an environment of 512 MiB ended at 192 MiB of history): how much memory the runtime takes for
//! each byte of a task's history. The runtime runs in a process of its own with its production parts, and the system says what
//! it takes. Two lengths of history, so that everything else the process holds falls out of the difference.
#![cfg(target_os = "linux")]
#[path = "support/fixture.rs"]
mod support;
use serde_json::{Value, json};
use std::{error::Error, path::PathBuf, process::Stdio, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_runtime::{Runtime, RuntimeConfig, RuntimeDeps, RuntimeInputs};
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, Event, ServerFrame};

type Fallible<T> = Result<T, Box<dyn Error>>;

const DIRECTORY: &str = "TQA_TEST_MEMORY_DIRECTORY";
const GATEWAY: &str = "TQA_TEST_MEMORY_GATEWAY";
const MIB: usize = 1024 * 1024;
/// One event's text.
const TEXT: usize = 16 * 1024;

/// Not a test: the runtime itself, started by the tests below in a process of its own, with the one thread that an
/// environment of one CPU gives it.
#[test]
#[ignore = "started by the tests of this file"]
fn the_runtime_itself() -> TestResult {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?
        .block_on(serve())
}

async fn serve() -> TestResult {
    let (Ok(directory), Ok(gateway_url)) = (std::env::var(DIRECTORY), std::env::var(GATEWAY))
    else {
        return Ok(());
    };
    let directory = PathBuf::from(directory);
    let config = RuntimeConfig::load(RuntimeInputs {
        gateway_url,
        egress_proxy_url: None,
        token_file: directory.join("credential"),
        workspace: directory.join("workspace"),
        state_dir: directory.join("state"),
        skills: directory.join("skills"),
        sync_before_result: false,
        memory: false,
        memory_person: None,
        time_zone: None,
    })?;
    Runtime::new(RuntimeDeps::production(config)?)?
        .run(CancellationToken::new())
        .await?;
    Ok(())
}

/// What makes a history long.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// One command that printed a great deal.
    Output,
    /// Results that a summary replaced.
    Results,
    /// The same, and the task's history file is gone: the run makes it anew from the whole journal.
    ResultsWithoutFile,
    /// Reasoning states that a summary replaced.
    States,
    /// The same results in many runs, as in a task that watches for days: only the last ones are kept (RT-I-120).
    Runs,
    /// And without the history file, which is then made from the gateway's journal.
    RunsWithoutFile,
    /// The same runs, and the person goes on from the third message: all behind it is left out.
    BackFar,
    /// All behind the third message was left out, and is brought back.
    BroughtBack,
}
impl Shape {
    const fn without_file(self) -> bool {
        matches!(self, Self::ResultsWithoutFile | Self::RunsWithoutFile)
    }
    const fn runs(self) -> bool {
        matches!(
            self,
            Self::Runs | Self::RunsWithoutFile | Self::BackFar | Self::BroughtBack
        )
    }
}
/// The steps of each run of [`Shape::Runs`].
const RUN: usize = 64;

/// A task of one ended run whose journal has `amount` bytes of `shape`; what the model is shown of it is small.
fn journal(shape: Shape, amount: usize) -> Fallible<Vec<ServerFrame>> {
    let long = amount / TEXT;
    let mut events = vec![
        json!({"type": "message.user", "text": "begin", "attachments": []}),
        json!({"type": "run.started", "run_id": "r-1"}),
    ];
    let mut ends = Vec::new();
    let steps = if matches!(shape, Shape::Output) {
        8
    } else {
        long + 8
    };
    for step in 1..=steps {
        let call = format!("c-{step}");
        let text = "r".repeat(if step <= long { TEXT } else { 16 });
        let index = step;
        let step = if shape.runs() {
            (step - 1) % RUN + 1
        } else {
            step
        };
        if step == 1 && index > 1 {
            events.push(json!({"type": "run.completed"}));
            events.push(json!({"type": "message.user", "text": "go on", "attachments": []}));
            events.push(json!({"type": "run.started"}));
        }
        events.push(json!({"type": "step.started", "step": step, "attempt": 1}));
        if matches!(shape, Shape::States) && index <= long {
            let item = json!({"type": "reasoning", "encrypted_content": text}).to_string();
            events.push(json!({"type": "reasoning.state", "protocol": "openai_chat", "route": "local", "model": "fake-model",
                "bytes": item.len(), "item": item}));
        }
        events.push(json!({"type": "tool.call", "call_id": call, "name": "shell", "arguments": {"command": "true"}}));
        events.push(json!({"type": "model.completed", "step": step, "attempt": 1, "finish_reason": "tool_calls"}));
        if matches!(shape, Shape::Output) && step == 1 {
            events.push(json!({"type": "tool.start", "call_id": call}));
            for chunk in 0..long {
                events.push(json!({"type": "tool.output", "call_id": call, "chunk": chunk, "last": chunk + 1 == long, "data": text}));
            }
            events
                .push(json!({"type": "tool.end", "call_id": call, "status": "ok", "exit_code": 0}));
        }
        let result = if shape.runs() || matches!(shape, Shape::Results | Shape::ResultsWithoutFile)
        {
            text
        } else {
            "done".into()
        };
        events.push(
            json!({"type": "tool.result", "call_id": call, "status": "ok", "content": result}),
        );
        events.push(json!({"type": "step.completed", "step": step, "duration_ms": 0}));
        ends.push(events.len());
        // A summary now and then, as in a task that goes on for days; it keeps the last six steps.
        if index % 32 == 0 || index == steps {
            events.push(json!({"type": "compaction", "through_seq": ends[index - 7], "source": "model", "version": 1,
                "summary": {"goal": "begin", "done": [], "pending": [], "decisions": [], "key_paths": [], "open_errors": []}}));
        }
    }
    events.push(json!({"type": "run.completed", "run_id": "r-1"}));
    let (mut step, mut last) = (Value::Null, String::new());
    let frames = events.into_iter().enumerate().map(|(index, mut event)| {
        // A run has its message's number in its name.
        if event["type"] == "message.user" {
            (step, last) = (Value::Null, format!("r-{}", index + 1));
        } else if matches!(event["type"].as_str(), Some("run.started" | "run.completed")) {
            event["run_id"] = json!(last);
        }
        if event["type"] == "step.started" {
            step = event["step"].clone();
        }
        let person = event["type"] == "message.user";
        let run = if person { Value::Null } else { json!(last) };
        let frame = json!({"type": "event", "seq": index + 1, "run_id": run, "step": step, "ts": "2002-01-01T00:00:00Z", "event": event});
        Ok(ServerFrame::parse(&serde_json::to_vec(&frame)?)?)
    });
    frames.collect()
}

/// A process's memory in bytes: now, and the most it ever had.
fn memory(process: u32) -> Fallible<(usize, usize)> {
    let status = std::fs::read_to_string(format!("/proc/{process}/status"))?;
    let read = |name: &str| -> Fallible<usize> {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        let number = line.and_then(|line| line.split_whitespace().next());
        Ok(number.ok_or("no such line")?.parse::<usize>()? * 1024)
    };
    Ok((read("VmRSS:")?, read("VmHWM:")?))
}

fn answers(frames: &[ServerFrame]) -> usize {
    let ends = frames.iter().filter(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::RunCompleted { .. },
                ..
            }
        )
    });
    ends.count()
}

/// The part of `journal` from its third message to its end.
fn behind_the_third(journal: &[ServerFrame]) -> Fallible<Value> {
    let mut messages = journal.iter().filter_map(|frame| match frame {
        ServerFrame::Event {
            seq,
            event: Event::MessageUser { .. },
            ..
        } => Some(*seq),
        _ => None,
    });
    Ok(json!([{"from": messages.nth(2).ok_or("no third message")?, "through": journal.len()}]))
}

/// Starts the runtime against `f`, sends one message, with a choice of what is left out when there is one, and waits until
/// `ends` runs have ended; then the runtime's memory.
async fn measured(f: Fixture, ends: usize, left_out: Option<Value>) -> Fallible<(usize, usize)> {
    f.gateway.set_bound(true);
    let mut runtime = tokio::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "the_runtime_itself", "--ignored", "--nocapture"])
        .env(DIRECTORY, f.directory.path())
        .env(GATEWAY, f.gateway.origin())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let process = runtime.id().ok_or("no process")?;
    f.gateway.wait_for_registrations(1).await?;
    let mut message = serde_json::to_value(user())?;
    if let Some(parts) = left_out {
        message["left_out"] = parts;
    }
    f.gateway.send_text(message.to_string()).await?;
    // The person's message waits behind the load.
    let answered = async {
        while answers(&f.gateway.stored()) < ends {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(
        tqa_testkit::deadline::scaled(Duration::from_mins(2)),
        answered,
    )
    .await?;
    let sent = f.gateway.model_requests();
    assert!(
        sent.iter()
            .all(|request| request.body.to_string().contains("question")),
        "control: no summary"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let taken = memory(process)?;
    runtime.kill().await?;
    f.gateway.shutdown().await?;
    Ok(taken)
}

/// The session of these tests: a window that nothing here fills, and room for many steps.
fn roomy() -> Fallible<ClientFrame> {
    let mut session = serde_json::to_value(session()?)?;
    session["route"]["context_window"] = json!(400_000);
    session["limits"]["max_steps"] = json!(400);
    session["limits"]["tool_result_bytes"] = json!(1024);
    Ok(ClientFrame::parse(&serde_json::to_vec(&session)?)?)
}

/// The memory of a runtime that loaded `amount` bytes of history and answered a message.
async fn taken(shape: Shape, amount: usize) -> Fallible<(usize, usize)> {
    let mut journal = journal(shape, amount)?;
    let through = tqa_context::summarised_through(&journal).ok_or("no summary")?;
    let ends = answers(&journal) + 1;
    let left_out = match shape {
        Shape::BackFar => Some(behind_the_third(&journal)?),
        Shape::BroughtBack => {
            let event = json!({"type": "history.left_out", "parts": behind_the_third(&journal)?});
            let choice = json!({"type": "event", "seq": journal.len() + 1, "run_id": null, "step": null, "ts": "2002-01-01T00:00:00Z", "event": event});
            journal.push(ServerFrame::parse(&serde_json::to_vec(&choice)?)?);
            Some(json!([]))
        }
        _ => None,
    };
    let f = Fixture::with_history(vec![answer()], journal).await?;
    if !shape.without_file() {
        let place = f.directory.path().join("workspace/.tqa/conversation");
        std::fs::create_dir_all(&place)?;
        let text =
            format!("# The task's summarised turns\n\n<!-- complete through_seq {through} -->\n");
        std::fs::write(place.join("history.md"), text)?;
    }
    f.gateway.set_session(roomy()?)?;
    measured(f, ends, left_out).await
}

/// What a command prints in each step of [`in_a_run`].
const PRINTED: usize = 60_000;

/// The memory of a runtime whose run had `steps` steps, each with a command that printed a great deal.
async fn in_a_run(steps: usize) -> Fallible<(usize, usize)> {
    let mut scripts: Vec<Script> = (0..steps)
        .map(|step| {
            let command = format!("echo {step}; head -c {PRINTED} /dev/zero | tr '\\0' x");
            Script::new(vec![Scripted::ToolCall {
                name: "shell".into(),
                arguments_json: json!({"command": command}).to_string(),
                split_into: 1,
            }])
        })
        .collect();
    scripts.push(answer());
    let f = Fixture::new(scripts).await?;
    f.gateway.set_session(roomy()?)?;
    measured(f, 1, None).await
}

/// Bytes of memory for each byte of history: at rest, and at the peak. In hundredths.
#[expect(
    clippy::print_stdout,
    reason = "the measured figures, for whoever runs it"
)]
async fn for_each_byte(shape: Shape) -> Fallible<(usize, usize)> {
    let (short, long) = (8 * MIB, 40 * MIB);
    let less = taken(shape, short).await?;
    let more = taken(shape, long).await?;
    let each = |less: usize, more: usize| more.saturating_sub(less) * 100 / (long - short);
    let each = (each(less.0, more.0), each(less.1, more.1));
    println!(
        "{shape:?}: {less:?} at 8 MiB, {more:?} at 40 MiB; hundredths for each byte, at rest and peak: {each:?}"
    );
    Ok(each)
}

// TEST: RT-I-116
#[tokio::test]
async fn rt_i_116_a_tools_output_takes_next_to_nothing() -> TestResult {
    let (_, peak) = for_each_byte(Shape::Output).await?;
    assert!(peak <= 30, "{peak} hundredths");
    Ok(())
}

// TEST: RT-I-116
#[tokio::test]
async fn rt_i_116_replaced_reasoning_states_take_next_to_nothing() -> TestResult {
    let (_, peak) = for_each_byte(Shape::States).await?;
    assert!(peak <= 100, "{peak} hundredths");
    Ok(())
}

// TEST: RT-I-116
#[tokio::test]
async fn rt_i_116_the_rest_stands_in_memory_once() -> TestResult {
    let (_, peak) = for_each_byte(Shape::Results).await?;
    assert!(peak <= 200, "{peak} hundredths");
    Ok(())
}

// TEST: RT-I-116
#[tokio::test]
async fn rt_i_116_also_when_the_history_file_is_made_anew() -> TestResult {
    let (_, peak) = for_each_byte(Shape::ResultsWithoutFile).await?;
    assert!(peak <= 400, "{peak} hundredths");
    Ok(())
}

// TEST: RT-I-120
/// A task of many runs keeps its last ones: five times the history takes next to nothing more, at the peak of its load too.
#[tokio::test]
async fn rt_i_120_a_task_of_many_runs_takes_no_more_memory() -> TestResult {
    let (_, peak) = for_each_byte(Shape::Runs).await?;
    assert!(peak <= 20, "{peak} hundredths");
    Ok(())
}

// TEST: RT-I-120
#[tokio::test]
async fn rt_i_120_nor_when_its_history_file_is_made_from_the_gateway() -> TestResult {
    let (_, peak) = for_each_byte(Shape::RunsWithoutFile).await?;
    assert!(peak <= 60, "{peak} hundredths");
    Ok(())
}

// TEST: RT-I-120
/// Going back to the third message of a long task, and bringing all of it back: the journal is read again for both, and no more of
/// it stands in memory. The history file is made anew with it, as it is another one.
#[tokio::test]
async fn rt_i_120_nor_when_the_person_goes_far_back_or_brings_it_all_back() -> TestResult {
    for shape in [Shape::BackFar, Shape::BroughtBack] {
        let (_, peak) = for_each_byte(shape).await?;
        assert!(peak <= 60, "{shape:?}: {peak} hundredths");
    }
    Ok(())
}

// TEST: RT-I-116
/// The run's own outputs aren't kept either, while it goes on. One copy is in the log until it is shortened, for a link that
/// has to catch up: 1.7 bytes for each byte printed, against 3.4 when the runner kept them too.
#[tokio::test]
#[expect(
    clippy::print_stdout,
    reason = "the measured figures, for whoever runs it"
)]
async fn rt_i_116_a_run_does_not_keep_what_its_commands_print() -> TestResult {
    let (short, long) = (10, 120);
    let (less, more) = (in_a_run(short).await?.1, in_a_run(long).await?.1);
    let printed = (long - short) * PRINTED;
    let peak = more.saturating_sub(less) * 100 / printed;
    println!(
        "in a run: {less} after {short} steps, {more} after {long}; hundredths for each byte printed: {peak}"
    );
    assert!(peak <= 250, "{peak} hundredths");
    Ok(())
}
