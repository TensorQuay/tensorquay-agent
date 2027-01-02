//! RT-I-122: a real runtime makes a long task's history file from the gateway's journal, beside the run (CORE-E-051 has the rules).
#[path = "support/long_journal.rs"]
mod long_journal;
#[path = "support/fixture.rs"]
mod support;
use long_journal::*;
use serde_json::json;
use std::{path::Path, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_context::{Filed, recorded_history, summarised_through};
use tqa_runtime::Runtime;
use tqa_types::{Event, ServerFrame};

/// The task's history file, whether or not it is there.
fn file(f: &Fixture) -> std::path::PathBuf {
    let folder = f.directory.path().join("workspace/.tqa");
    // The task's own folder; a .gitignore lies beside it.
    let task = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .find(|entry| entry.path().is_dir());
    task.map_or(folder, |task| task.path()).join("history.md")
}

fn wanted(whole: &[ServerFrame], place: &Path) -> Fallible<String> {
    let filed = Filed {
        through: summarised_through(whole).ok_or("no summary")?,
        first_message: false,
        choice: None,
    };
    tqa_context::write_history_as(place, &recorded_history(whole)?, false, filed)?;
    Ok(std::fs::read_to_string(place.join("history.md"))?)
}

// TEST: RT-I-122
/// More than one page of journal and no file: the first answer doesn't wait for it and says that it isn't there yet; the next
/// one, once it is there, sends the model to it.
#[tokio::test]
async fn rt_i_122_a_long_tasks_file_is_made_beside_the_run() -> TestResult {
    let whole = journal(5)?;
    assert!(whole.len() > 300, "control: more than one page");
    let f = Fixture::with_history(vec![answer(), answer()], whole.clone()).await?;
    f.gateway.set_bound(true);
    let mut deps = f.deps()?;
    deps.limits.filed_beside_from = 100;
    let runtime = Runtime::new(deps)?;
    let shutdown = CancellationToken::new();
    let token = shutdown.clone();
    let task = tokio::spawn(async move { runtime.run(token).await });
    f.gateway.wait_for_registrations(1).await?;

    let before = completed(&f);
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) > before).await?;
    let first = f.gateway.model_requests()[0].body["messages"].to_string();
    assert!(
        first.contains("isn't there yet") && !first.contains("search it (grep"),
        "{first}"
    );
    wait_for(|| file(&f).exists()).await?;
    let place = tempfile::tempdir()?;
    assert_eq!(
        std::fs::read_to_string(file(&f))?,
        wanted(&whole, place.path())?
    );

    let mut asked = 0;
    while completed(&f) < before + 2 {
        // A runtime that still puts the last run away refuses, and is asked again.
        f.gateway.send(user()).await?;
        asked += 1;
        assert!(asked < 100, "the second message was never taken");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let second = f.gateway.model_requests()[1].body["messages"].to_string();
    assert!(
        second.contains("search it (grep") && !second.contains("isn't there yet"),
        "{second}"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-124
/// The environment was announced and the project set up in the first run, long before the last summary: a start does neither
/// again.
#[tokio::test]
async fn rt_i_124_a_start_repeats_nothing_from_before_the_beginning() -> TestResult {
    let mut whole = journal(5)?;
    let set_up = [
        Event::EnvironmentChanged {
            template: "workstation".into(),
            capabilities: vec![tqa_types::Capability::Shell],
            version: Some(3),
        },
        Event::WorkspaceClone {
            status: tqa_types::WorkspaceCloneStatus::Completed,
            code: None,
            message: "The repository is there".into(),
        },
    ];
    // Behind the first run, its numbers and those of all that follow moved on by two.
    let first = whole.len() / 5;
    let mut value = serde_json::to_value(&whole[first..])?;
    moved(&mut value, first as u64);
    whole.truncate(first);
    for event in set_up {
        add(&mut whole, None, None, event);
    }
    for frame in value.as_array().ok_or("frames")? {
        whole.push(ServerFrame::parse(&serde_json::to_vec(frame)?)?);
    }
    assert!(tqa_context::from_summary(&whole).is_some(), "control");
    let f = Fixture::with_history(vec![answer()], whole.clone()).await?;
    let mut session = serde_json::to_value(session()?)?;
    session["environment"] = json!({"template": "workstation", "digest": format!("sha256:{}", "a".repeat(64)), "capabilities": ["shell"], "version": 3});
    session["workspace"]["clone"] = json!({"url": "https://git.example/repo"});
    let session = tqa_types::ClientFrame::parse(&serde_json::to_vec(&session)?)?;
    f.gateway.set_session(session)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    let before = completed(&f);
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) > before).await?;
    stop(shutdown, task).await?;
    let since = f.gateway.stored().split_off(whole.len());
    let kinds = since.iter().filter_map(|frame| match frame {
        ServerFrame::Event { event, .. } => Some(event_name(event)),
        _ => None,
    });
    let kinds: Vec<String> = kinds.collect();
    assert!(
        !kinds
            .iter()
            .any(|kind| kind == "environment.changed" || kind == "workspace.clone"),
        "{kinds:?}"
    );
    f.gateway.shutdown().await?;
    Ok(())
}

/// Every number and every name of a run behind `first`, two further on.
fn moved(value: &mut serde_json::Value, first: u64) {
    match value {
        serde_json::Value::Array(items) => items.iter_mut().for_each(|item| moved(item, first)),
        serde_json::Value::Object(fields) => {
            for (name, field) in fields {
                if matches!(name.as_str(), "seq" | "through_seq") {
                    let number = field.as_u64().unwrap_or_default();
                    *field = json!(number + 2 * u64::from(number > first));
                } else {
                    moved(field, first);
                }
            }
        }
        serde_json::Value::String(text) => {
            if let Some(rest) = text.strip_prefix("r-") {
                let (number, tail) = rest.split_at(rest.find('-').unwrap_or(rest.len()));
                if let Ok(number) = number.parse::<u64>() {
                    *text = format!("r-{}{tail}", number + 2);
                }
            }
        }
        _ => {}
    }
}

/// Lets each wait for the choice pass, as long as there are any, until one more run has completed than `before`.
async fn waits_out(f: &Fixture, before: usize) -> TestResult {
    for wait in [100, 200, 400, 800, 1_500].map(Duration::from_millis) {
        let waits = || f.sleeper.pending_durations().contains(&wait);
        wait_for(|| waits() || completed(f) > before).await?;
        if waits() {
            f.clock.advance(wait)?;
        }
    }
    wait_for(|| completed(f) > before).await?;
    Ok(())
}

// TEST: RT-I-133
/// Right after going back the gateway may not have stored the choice yet, and no file is made without it (CORE-E-064). It is
/// asked again for some seconds, so the person's first question already has the file; after them the run goes on without it.
#[tokio::test]
async fn rt_i_133_a_choice_that_is_stored_a_moment_later_is_waited_for() -> TestResult {
    for (late, there) in [(3, true), (100, false)] {
        let whole = journal(5)?;
        let from = whole.iter().find_map(|frame| match frame {
            ServerFrame::Event {
                seq,
                event: Event::MessageUser { text, .. },
                ..
            } if text == "request 5" => Some(*seq),
            _ => None,
        });
        let part = json!([{"from": from.ok_or("no fifth")?, "through": whole.len()}]);
        let f = Fixture::with_history(vec![answer()], whole.clone()).await?;
        announces(&f, Some(tqa_types::HISTORY_FROM_SUMMARY_REVISION))?;
        f.gateway.set_bound(true);
        let (shutdown, task) = f.launch()?;
        f.gateway.wait_for_registrations(1).await?;
        let before = completed(&f);
        f.gateway.set_choice_late(late);
        let message = json!({"type": "user.message", "text": "question", "attachments": [], "left_out": part});
        f.gateway.send_text(message.to_string()).await?;
        waits_out(&f, before).await?;
        let asked = f.gateway.model_requests()[0].body["messages"].to_string();
        assert_eq!(
            asked.contains("search it (grep"),
            there,
            "{late} late: {asked}"
        );
        assert_eq!(file(&f).exists(), there, "{late} late");
        assert!(!asked.contains("request 5"), "control: it is left out");
        // Asked six times for the file, and before that perhaps for the memory: never for ever.
        let used = late - f.gateway.choice_late();
        assert!(used == late || (6..=8).contains(&used), "{used} answers");
        stop(shutdown, task).await?;
        f.gateway.shutdown().await?;
    }
    Ok(())
}
