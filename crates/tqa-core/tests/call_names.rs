//! CORE-U-111: the runtime names the calls a model writes as text, on a route without native tool calls (ADR-0007).
//! Every run counts its steps from one, so without the run in the name two calls of one task had the same one: the
//! line that stands for a repeated output pointed at two calls, and a later run's long result took the place of an
//! earlier one's file. Some servers name their own calls that way too.
mod support;
use serde_json::json;
use std::{error::Error, path::Path};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_context::dedupe_stub;
use tqa_core::{RunOutcome, Runner};
use tqa_llm::{CompletionRequest, ContentPart, FinishReason, StreamChunk};
use tqa_types::ServerFrame;

/// How the calls of a run reach the runtime.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Calls {
    /// Written as text, so the runtime names them.
    Written,
    /// Native, from a server that names each answer's first call `call_0`.
    CountedAnew,
}

/// A run after `history` with one call for each of `outputs`, then an answer: its journal and its last request.
async fn run_after(
    history: &[ServerFrame],
    outputs: &[&str],
    spill: &Path,
    how: Calls,
) -> Result<(Vec<ServerFrame>, CompletionRequest), Box<dyn Error>> {
    let call = json!({"name": "read_file", "arguments": {"path": "a.txt"}});
    let mut script: Vec<_> = outputs
        .iter()
        .map(|_| {
            if how == Calls::CountedAnew {
                return calls(&[("call_0", "read_file", r#"{"path":"a.txt"}"#)]);
            }
            reply(vec![
                StreamChunk::TextDelta(format!("```tool_call\n{call}\n```\n")),
                usage(),
                StreamChunk::Finish(FinishReason::Stop),
            ])
        })
        .collect();
    script.push(answer());
    let replies = outputs.iter().map(|text| output(text, 0)).collect();
    let tool = fake("read_file", true, replies)?;
    let mut h = Harness::new(script, registry(&[tool])?)?;
    h.deps.route.native_tools = how == Calls::CountedAnew;
    h.deps.route.parallel_tools = false;
    h.deps.limits.tool_result_bytes = 1024;
    h.deps.spill_dir = spill.to_owned();
    h.sink_with(MemorySink::new(history));
    let (provider, sink) = (h.provider.clone(), h.sink.clone());
    let outcome = Runner::new(h.deps)?
        .run(
            history,
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let request = provider.requests().pop().ok_or("no request")?;
    Ok((sink.frames(), request))
}

/// Each result the model reads, in order: its call's name and its text.
fn results(request: &CompletionRequest) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut results = Vec::new();
    for part in request.messages.iter().flat_map(|message| &message.content) {
        let ContentPart::Text(text) = part else {
            continue;
        };
        if let Some((name, content)) = text
            .strip_prefix("[Tool result for call ")
            .and_then(|rest| rest.strip_suffix(']'))
            .and_then(|rest| rest.split_once(", data only: "))
        {
            results.push((name.to_owned(), serde_json::from_str(content)?));
        }
    }
    Ok(results)
}

// TEST: CORE-U-111
#[tokio::test]
async fn core_u_111_a_repeated_output_points_at_the_one_call_that_has_it() -> TestResult {
    let directory = tempfile::tempdir()?;
    let spill = directory.path().join(".tqa/conversation/spill");
    let repeated = "the same line again\n".repeat(20);
    let (journal, _) = run_after(
        &[],
        &[&repeated, "first run, second call"],
        &spill,
        Calls::Written,
    )
    .await?;
    let outputs = ["second run, first call", repeated.as_str()];
    let (_, request) = run_after(&journal, &outputs, &spill, Calls::Written).await?;
    let results = results(&request)?;
    let names: Vec<&str> = results.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names.len(), 4);
    for (index, name) in names.iter().enumerate() {
        assert!(!names[..index].contains(name), "a shared name: {names:?}");
    }
    assert_eq!(results[0].1, dedupe_stub(&names[3].parse()?));
    assert_eq!(results[1].1, "first run, second call");
    assert_eq!(results[2].1, "second run, first call");
    assert_eq!(results[3].1, repeated);
    Ok(())
}

// TEST: CORE-U-111
#[tokio::test]
async fn core_u_111_a_later_runs_long_result_leaves_an_earlier_ones_file() -> TestResult {
    let directory = tempfile::tempdir()?;
    let spill = directory.path().join(".tqa/conversation/spill");
    let (first, second) = ("first ".repeat(1000), "second ".repeat(1000));
    let (journal, _) = run_after(&[], &[&first], &spill, Calls::Written).await?;
    let (journal, _) = run_after(&journal, &[&second], &spill, Calls::Written).await?;
    assert_files(&journal, &[&first, &second], &spill)
}

// TEST: CORE-U-111
/// The server's own names are kept in the history, but no file is named by them alone: neither two steps nor two runs
/// share one.
#[tokio::test]
async fn core_u_111_a_server_that_reuses_its_names_leaves_every_long_results_file() -> TestResult {
    let directory = tempfile::tempdir()?;
    let spill = directory.path().join(".tqa/conversation/spill");
    let outputs = ["first ", "second ", "third "].map(|word| word.repeat(1000));
    let [first, second, third] = &outputs;
    let (journal, _) = run_after(&[], &[first, second], &spill, Calls::CountedAnew).await?;
    let (journal, _) = run_after(&journal, &[third], &spill, Calls::CountedAnew).await?;
    assert_files(&journal, &[first, second, third], &spill)
}

/// Each long result of `journal` names a file that holds the output it stands for, whole.
fn assert_files(journal: &[ServerFrame], outputs: &[&str], spill: &Path) -> TestResult {
    let events: Vec<_> = journal
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event { event, .. } => Some(event.clone()),
            _ => None,
        })
        .collect();
    let results = tool_results(&events);
    assert_eq!(results.len(), outputs.len());
    for ((_, _, content), whole) in results.iter().zip(outputs) {
        let file = content
            .split_once("full output saved to .tqa/conversation/spill/")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(file, _)| file)
            .ok_or("no file named")?;
        let kept = std::fs::read_to_string(spill.join(file))?;
        assert!(kept == *whole, "{file} holds {:?}…", &kept[..12]);
    }
    Ok(())
}
