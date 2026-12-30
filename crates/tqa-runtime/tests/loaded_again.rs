//! RT-I-125: the memory holds a long task from its last summary on, and one event for each part that is left out. A choice that
//! says anything else of what is gone needs the journal again: the runtime reads it before the run, and the model gets what the
//! whole journal gives (CTX-U-040 has the rules).
#[path = "support/long_journal.rs"]
mod long_journal;
#[path = "support/fixture.rs"]
mod support;
use long_journal::*;
use serde_json::{Value, json};
use support::*;
use tqa_context::{COMPACTION_SUMMARY_PREFIX, project_turn};
use tqa_types::{Event, ServerFrame};

/// A message with a choice, to its run's end; the request that went out for it.
async fn say(f: &Fixture, text: &str, left_out: &Value) -> Fallible<String> {
    let (runs, asked) = (completed(f), f.gateway.model_requests().len());
    let frame =
        json!({"type": "user.message", "text": text, "attachments": [], "left_out": left_out});
    f.gateway.send_text(frame.to_string()).await?;
    wait_for(|| completed(f) > runs).await?;
    let requests = f.gateway.model_requests();
    let request = requests.get(asked).ok_or("the model wasn't asked")?;
    Ok(request.body["messages"].to_string())
}
/// `request` holds, in order, all that the whole journal gives for the run that was asked for last. The summary's own text names
/// the history file, which the journal's doesn't yet.
fn as_the_whole_gives(f: &Fixture, request: &str) -> TestResult {
    let whole = f.gateway.stored();
    let started = whole.iter().rposition(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::RunStarted { .. },
                ..
            }
        )
    });
    let wanted = project_turn(&whole[..=started.ok_or("no run")?])?.messages;
    let mut rest = request;
    for message in &wanted {
        if message.text.starts_with(COMPACTION_SUMMARY_PREFIX) {
            continue;
        }
        let text = serde_json::to_string(&message.text)?;
        let text = text.trim_matches('"');
        let at = rest.find(text).ok_or(format!("lacks {text}"))?;
        rest = &rest[at + text.len()..];
    }
    // Of the results alone: "line 3 of 2".
    let digit = |text: &str| text.starts_with(|first: char| first.is_ascii_digit());
    let results = |text: &str| {
        text.split("line ")
            .skip(1)
            .filter(|rest| digit(rest))
            .count()
    };
    let told: usize = wanted.iter().map(|message| results(&message.text)).sum();
    assert_eq!(results(request), told, "more than the whole gives");
    Ok(())
}

// TEST: RT-I-125
/// Back to the third of six runs, on in a new direction, then a part in the middle instead, then everything brought back: each
/// time the memory lacks something, and each request is the one that the whole journal gives.
#[tokio::test]
async fn rt_i_125_each_choice_gets_what_the_whole_journal_gives() -> TestResult {
    each_choice(None).await
}

// TEST: RT-I-125
/// The same from a gateway that gives every choice with the first page: one reading is enough.
#[tokio::test]
async fn rt_i_125_nor_does_a_gateway_that_gives_the_choices_change_it() -> TestResult {
    each_choice(Some(tqa_types::HISTORY_FROM_SUMMARY_REVISION)).await
}

async fn each_choice(revision: Option<u16>) -> TestResult {
    let whole = journal(6)?;
    let cut = tqa_context::from_summary(&whole).ok_or("control: it wasn't cut")?;
    assert!(cut.len() * 3 < whole.len(), "control");
    let f = Fixture::with_history((0..4).map(|_| answer()).collect(), whole.clone()).await?;
    announces(&f, revision)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;

    let far = part(&whole, 3, None)?;
    let request = say(&f, "another way", &far).await?;
    as_the_whole_gives(&f, &request)?;
    assert!(request.contains("line 12 of 2") && !request.contains(" of 6"));

    // The same choice again: what the run loaded stays with the memory.
    let request = say(&f, "go on", &far).await?;
    as_the_whole_gives(&f, &request)?;

    let middle = part(&whole, 2, Some(4))?;
    let request = say(&f, "not the middle", &middle).await?;
    as_the_whole_gives(&f, &request)?;
    assert!(request.contains("line 12 of 6") && !request.contains(" of 3"));

    let request = say(&f, "all of it", &json!([])).await?;
    as_the_whole_gives(&f, &request)?;
    assert!(request.contains("line 12 of 6"));
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-125
/// A start on a journal that ends with such a choice: the first loading can't know it, and the run has the right history.
#[tokio::test]
async fn rt_i_125_a_start_on_a_choice_that_reaches_far_back() -> TestResult {
    let mut whole = journal(6)?;
    let parts = part(&whole, 3, None)?;
    let choice = Event::HistoryLeftOut {
        parts: serde_json::from_value(parts.clone())?,
    };
    add(&mut whole, None, None, choice);
    let f = Fixture::with_history(vec![answer()], whole).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    let request = say(&f, "another way", &parts).await?;
    as_the_whole_gives(&f, &request)?;
    assert!(!request.contains(" of 6"), "{request}");
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-125
/// The gateway's store is away when the choice comes: nothing is sent, the message and its choice are in the journal, and the
/// next message has what it needs without a word more.
#[tokio::test]
async fn rt_i_125_without_the_journal_nothing_is_sent_and_the_next_message_has_it() -> TestResult {
    let whole = journal(6)?;
    let f = Fixture::with_history(vec![answer(), answer()], whole.clone()).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    // The first loading is over: it has to have the store.
    say(&f, "a question", &json!([])).await?;
    let before = f.gateway.stored().len();
    let parts = part(&f.gateway.stored(), 3, None)?;
    f.gateway.set_history_away(true);
    let frame = json!({"type": "user.message", "text": "another way", "attachments": [], "left_out": parts});
    f.gateway.send_text(frame.to_string()).await?;
    let since = || f.gateway.stored().split_off(before);
    let failed = |frame: &ServerFrame| matches!(frame, ServerFrame::Event { event: Event::RunFailed { reason, .. }, .. } if reason.contains("could not be loaded"));
    let ended = wait_for(|| since().iter().any(failed)).await;
    assert!(
        ended.is_ok(),
        "{:?}, the runtime ended: {}",
        since(),
        task.is_finished()
    );
    assert_eq!(f.gateway.model_requests().len(), 1, "something was sent");
    let kinds: Vec<String> = since()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event { event, .. } => Some(event_name(event)),
            _ => None,
        })
        .collect();
    let written = [
        "history.left_out",
        "message.user",
        "run.started",
        "run.failed",
    ];
    assert!(kinds.ends_with(&written.map(String::from)), "{kinds:?}");

    f.gateway.set_history_away(false);
    let request = say(&f, "again", &parts).await?;
    as_the_whole_gives(&f, &request)?;
    assert!(!request.contains(" of 6"), "{request}");
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-125
/// The gateway hasn't stored the last run yet when the choice comes: what it lacks stands behind what it has.
#[tokio::test]
async fn rt_i_125_what_is_not_stored_yet_comes_from_the_memory() -> TestResult {
    let whole = journal(6)?;
    let f = Fixture::with_history(vec![answer(), answer()], whole.clone()).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.set_store_stalled(true);
    f.gateway.send(user()).await?;
    wait_for(|| f.gateway.model_requests().len() == 1).await?;
    let middle = part(&whole, 2, Some(4))?;
    let frame = json!({"type": "user.message", "text": "not the middle", "attachments": [], "left_out": middle});
    let mut sent = 0;
    while f.gateway.model_requests().len() < 2 {
        // Refused while the run before it ends.
        f.gateway.send_text(frame.to_string()).await?;
        sent += 1;
        assert!(sent < 100, "the choice was never taken");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        f.gateway.stored().len(),
        whole.len(),
        "control: nothing is stored since"
    );
    let request = f.gateway.model_requests()[1].body["messages"].to_string();
    assert!(
        request.contains("line 12 of 6") && !request.contains(" of 3"),
        "{request}"
    );
    f.gateway.set_store_stalled(false);
    wait_for(|| completed(&f) >= 8).await?;
    as_the_whole_gives(&f, &request)?;
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-125
/// Stop while the journal is read, which can take long: the message is there and its run has begun, so there is a run to stop, and
/// it stops at once. Nothing was sent; the same message again has all it needs.
#[tokio::test]
async fn rt_i_125_stop_ends_the_loading_at_once() -> TestResult {
    let whole = journal(6)?;
    let f = Fixture::with_history(vec![answer(), answer()], whole).await?;
    f.gateway.set_bound(true);
    announces(&f, Some(tqa_types::HISTORY_FROM_SUMMARY_REVISION))?;
    let mut deps = f.deps()?;
    // The clock goes on for twice three seconds while one answer is waited for.
    deps.limits.io_timeout = std::time::Duration::from_secs(8);
    let runtime = tqa_runtime::Runtime::new(deps)?;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let token = shutdown.clone();
    let task = tokio::spawn(async move { runtime.run(token).await });
    f.gateway.wait_for_registrations(1).await?;
    say(&f, "a question", &json!([])).await?;
    let parts = part(&f.gateway.stored(), 3, None)?;
    let before = f.gateway.stored().len();
    f.gateway.hold_history(true);
    let frame = json!({"type": "user.message", "text": "another way", "attachments": [], "left_out": parts});
    f.gateway.send_text(frame.to_string()).await?;
    let since = || f.gateway.stored().split_off(before);
    let run = || {
        since().iter().find_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::RunStarted { run_id },
                ..
            } => Some(run_id.clone()),
            _ => None,
        })
    };
    wait_for(|| run().is_some()).await?;
    let run_id = run().ok_or("no run")?;
    // Its person is told once that takes long, past the journal.
    let long = std::time::Duration::from_secs(3);
    let told = || {
        let frames = f.gateway.frames();
        let said = |frame: &&ServerFrame| matches!(frame, ServerFrame::RunLoading { run_id: said } if *said == run_id);
        frames.iter().filter(said).count()
    };
    assert_eq!(told(), 0, "at once");
    for times in 1..=2 {
        wait_for(|| f.sleeper.pending_durations().contains(&long)).await?;
        f.clock.advance(long)?;
        wait_for(|| told() == times).await?;
    }
    f.gateway
        .send(tqa_types::ClientFrame::RunCancel { run_id })
        .await?;
    let kinds = || -> Vec<String> {
        let events = since().into_iter().filter_map(|frame| match frame {
            ServerFrame::Event { event, .. } => Some(event_name(&event)),
            _ => None,
        });
        events.collect()
    };
    wait_for(|| kinds().last().is_some_and(|kind| kind == "run.cancelled")).await?;
    let written = [
        "history.left_out",
        "message.user",
        "run.started",
        "run.cancelled",
    ];
    assert_eq!(kinds(), written, "still held");
    assert_eq!(f.gateway.model_requests().len(), 1, "something was sent");

    f.gateway.hold_history(false);
    let request = say(&f, "another way", &parts).await?;
    as_the_whole_gives(&f, &request)?;
    assert!(!request.contains(" of 6"), "{request}");
    assert!(
        !kinds().contains(&"run.resumed".to_owned()),
        "{:?}",
        kinds()
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-125
/// A gateway from before the word would end the link over it, so it isn't told; the run loads all the same.
#[tokio::test]
async fn rt_i_125_an_older_gateway_is_not_told_that_it_loads() -> TestResult {
    let f = Fixture::with_history(vec![answer(), answer()], journal(6)?).await?;
    f.gateway.set_bound(true);
    announces(&f, Some(tqa_types::HISTORY_FROM_SUMMARY_REVISION - 1))?;
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    say(&f, "a question", &json!([])).await?;
    let parts = part(&f.gateway.stored(), 3, None)?;
    let before = f.gateway.stored().len();
    f.gateway.hold_history(true);
    let frame = json!({"type": "user.message", "text": "another way", "attachments": [], "left_out": parts});
    f.gateway.send_text(frame.to_string()).await?;
    // The choice, the message and the run's beginning.
    wait_for(|| f.gateway.stored().len() == before + 3).await?;
    let long = std::time::Duration::from_secs(3);
    let answers = tqa_runtime::RuntimeLimits::RECOMMENDED.io_timeout;
    wait_for(|| f.sleeper.pending_durations().contains(&answers)).await?;
    f.clock.advance(long)?;
    f.gateway.hold_history(false);
    wait_for(|| f.gateway.model_requests().len() == 2).await?;
    let told = f.gateway.frames();
    let told = told
        .iter()
        .any(|frame| matches!(frame, ServerFrame::RunLoading { .. }));
    assert!(!told, "an older gateway was told");
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}
