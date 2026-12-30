//! RT-I-100 to RT-I-102: what the runtime does with a part of the task that its person left out (`left_out` on the
//! message, revision 19). It writes the choice into the journal once, just before the message that carries it, and never
//! for a message it doesn't take; a restart and a new sandbox give the model the same messages; and a choice the journal
//! doesn't bear out fails the run with its reason, sends nothing, and ends as soon as everything is brought back.
//! RT-I-103: a failed run says what kind of failure it was. Messages and events are written on the wire's own JSON.
#[path = "support/fixture.rs"]
mod support;
use serde_json::{Value, json};
use std::time::Duration;
use support::*;
use tqa_testkit::{Script, Scripted};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// Stands only in what is left out.
const WORD: &str = "marzipan";
/// How the line begins that says where the person went back to (CTX-U-030 has the whole of it).
const SEAM: &str = "The person went back to this point.";

/// The journal as the gateway holds it, on the wire's JSON.
fn journal(f: &Fixture) -> Fallible<Vec<Value>> {
    Ok(f.gateway
        .stored()
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<_, _>>()?)
}
fn kind(frame: &Value) -> &str {
    frame["event"]["type"].as_str().unwrap_or_default()
}
fn count(f: &Fixture, name: &str) -> Fallible<usize> {
    Ok(journal(f)?
        .iter()
        .filter(|frame| kind(frame) == name)
        .count())
}
/// Every choice in the journal, in order.
fn choices(f: &Fixture) -> Fallible<Vec<Value>> {
    Ok(journal(f)?
        .iter()
        .filter(|frame| kind(frame) == "history.left_out")
        .map(|frame| frame["event"]["parts"].clone())
        .collect())
}
/// What the model got with request `index`, as one text.
fn asked(f: &Fixture, index: usize) -> Fallible<String> {
    let requests = f.gateway.model_requests();
    let request = requests.get(index).ok_or("the model wasn't asked")?;
    Ok(request.body["messages"].to_string())
}
/// A message of the person, or of whoever `more` says, with the choice when there is one.
async fn say(f: &Fixture, text: &str, left_out: Option<&Value>, more: Value) -> TestResult {
    let mut frame = json!({"type":"user.message","text":text,"attachments":[]});
    let fields = frame.as_object_mut().ok_or("frame")?;
    if let Some(parts) = left_out {
        fields.insert("left_out".into(), parts.clone());
    }
    if let Value::Object(more) = more {
        fields.extend(more);
    }
    Ok(f.gateway.send_text(frame.to_string()).await?)
}
/// Waits until the gateway holds the end of `runs` runs, however they ended.
async fn ended(f: &Fixture, runs: usize) -> TestResult {
    wait_for(|| {
        let ends = ["run.completed", "run.failed", "run.cancelled"];
        journal(f).is_ok_and(|frames| {
            frames
                .iter()
                .filter(|frame| ends.contains(&kind(frame)))
                .count()
                >= runs
        })
    })
    .await
}
/// One turn from its message to its run's end; what the journal then ends with.
async fn turn(f: &Fixture, text: &str, left_out: Option<&Value>, runs: usize) -> Fallible<u64> {
    say(f, text, left_out, json!({})).await?;
    ended(f, runs).await?;
    last(f)
}
fn last(f: &Fixture) -> Fallible<u64> {
    Ok(journal(f)?.last().ok_or("an empty journal")?["seq"]
        .as_u64()
        .ok_or("no sequence")?)
}
fn answers(count: usize) -> Vec<Script> {
    (0..count).map(|_| answer()).collect()
}
/// One good turn, then one with the word; the part that holds the second.
async fn two_turns(f: &Fixture) -> Fallible<Value> {
    let first = turn(f, "one", None, 1).await?;
    let through = turn(f, &format!("Say {WORD}"), None, 2).await?;
    Ok(json!([{"from": first + 1, "through": through}]))
}

// TEST: RT-I-100
#[tokio::test]
async fn rt_i_100_the_choice_is_written_once_just_before_its_message() -> TestResult {
    let f = Fixture::new(answers(6)).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    let part = two_turns(&f).await?;
    assert!(asked(&f, 1)?.contains(WORD), "the word never was there");

    let before = last(&f)?;
    turn(&f, "three", Some(&part), 3).await?;
    let frames = journal(&f)?;
    let new: Vec<&Value> = frames
        .iter()
        .filter(|frame| frame["seq"].as_u64() > Some(before))
        .collect();
    assert_eq!(
        new.iter()
            .take(3)
            .map(|frame| kind(frame))
            .collect::<Vec<_>>(),
        ["history.left_out", "message.user", "run.started"]
    );
    assert_eq!(new[0]["event"]["parts"], part);
    assert_eq!(new[0]["run_id"], Value::Null, "it belongs to no run");
    assert_eq!(new[1]["event"]["text"], "three");
    assert!(
        new[1]["event"].get("left_out").is_none(),
        "said once, by its own event: {}",
        new[1]
    );
    let request = asked(&f, 2)?;
    assert!(!request.contains(WORD) && request.contains(SEAM) && request.contains("three"));

    // Every turn carries the choice; only a new one is written. A turn nobody typed carries it as well.
    turn(&f, "four", Some(&part), 4).await?;
    say(
        &f,
        "Your watcher w1 printed this. news",
        Some(&part),
        json!({"origin":{"kind":"watcher","watcher":"w1"}}),
    )
    .await?;
    ended(&f, 5).await?;
    // And one that says nothing changes nothing.
    turn(&f, "six", None, 6).await?;
    assert_eq!(choices(&f)?, [part]);
    for index in 3..6 {
        assert!(!asked(&f, index)?.contains(WORD), "request {index}");
    }
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-100
#[tokio::test]
async fn rt_i_100_brought_back_is_written_too_and_nothing_to_bring_back_is_not() -> TestResult {
    let f = Fixture::new(answers(5)).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    // Nothing was ever left out: an empty list says what is so already.
    let first = turn(&f, "one", Some(&json!([])), 1).await?;
    let through = turn(&f, &format!("Say {WORD}"), None, 2).await?;
    assert!(choices(&f)?.is_empty(), "written though nothing changed");

    let part = json!([{"from": first + 1, "through": through}]);
    turn(&f, "three", Some(&part), 3).await?;
    assert!(!asked(&f, 2)?.contains(WORD));
    turn(&f, "four", Some(&json!([])), 4).await?;
    turn(&f, "five", Some(&json!([])), 5).await?;
    assert_eq!(choices(&f)?, [part, json!([])]);
    for index in [3, 4] {
        let request = asked(&f, index)?;
        assert!(
            request.contains(WORD) && !request.contains(SEAM),
            "{request}"
        );
    }
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-100
/// A message the runtime doesn't take leaves nothing behind: its choice comes again with the message that is taken.
#[tokio::test]
async fn rt_i_100_a_message_refused_as_busy_writes_no_choice() -> TestResult {
    let long = Script::new(vec![
        Scripted::Text("so far".into()),
        Scripted::Delay(Duration::from_secs(20)),
        Scripted::Text("answer".into()),
    ]);
    let f = Fixture::new(vec![answer(), answer(), long, answer()]).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    let part = two_turns(&f).await?;
    say(&f, "three", None, json!({})).await?;
    wait_for(|| {
        f.sleeper
            .pending_durations()
            .contains(&Duration::from_secs(20))
    })
    .await?;
    say(&f, "too early", Some(&part), json!({})).await?;
    wait_for(|| {
        f.gateway.frames().iter().any(|frame| {
            serde_json::to_value(frame)
                .is_ok_and(|frame| frame["type"] == "error" && frame["code"] == "busy")
        })
    })
    .await?;
    f.advance_when_idle(Duration::from_secs(20)).await?;
    ended(&f, 3).await?;
    assert!(choices(&f)?.is_empty());
    turn(&f, "too early", Some(&part), 4).await?;
    assert_eq!(choices(&f)?, [part]);
    assert!(!asked(&f, 3)?.contains(WORD));
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

/// Frames as the gateway kept them: one good turn, one with the word, then `more`.
fn kept(more: &[Value]) -> Fallible<Vec<tqa_types::ServerFrame>> {
    let whole = |run: &str, text: &str, said: &str| {
        let step = |event: Value| (json!(run), json!(1), event);
        vec![
            (
                Value::Null,
                Value::Null,
                json!({"type":"message.user","text":text,"attachments":[]}),
            ),
            (
                json!(run),
                Value::Null,
                json!({"type":"run.started","run_id":run}),
            ),
            step(json!({"type":"step.started","step":1,"attempt":1})),
            step(json!({"type":"text.delta","text":said})),
            step(json!({"type":"model.completed","step":1,"attempt":1,"finish_reason":"stop"})),
            step(json!({"type":"step.completed","step":1,"duration_ms":1})),
            (
                json!(run),
                Value::Null,
                json!({"type":"run.completed","run_id":run}),
            ),
        ]
    };
    let mut events = whole("r-1", "one", "answer");
    events.extend(whole("r-2", &format!("Say {WORD}"), WORD));
    for event in more {
        let run = event["run_id"].clone();
        events.push((run, Value::Null, event.clone()));
    }
    let frames: Vec<Value> = events
        .into_iter()
        .zip(1..)
        .map(|((run, step, event), seq)| {
            json!({"type":"event","seq":seq,"run_id":run,"step":step,"ts":"2026-12-24T00:00:00Z","event":event})
        })
        .collect();
    Ok(serde_json::from_value(json!(frames))?)
}
/// The second turn of [`kept`].
fn second() -> Value {
    json!([{"from":8,"through":14}])
}

// TEST: RT-I-100
/// The sandbox went just between the two writes: the choice is in the journal, its message isn't. The gateway sends the
/// message again, and the choice isn't written a second time.
#[tokio::test]
async fn rt_i_100_a_stop_between_the_choice_and_its_message_writes_it_once() -> TestResult {
    let choice = json!({"type":"history.left_out","parts":second()});
    let f = Fixture::with_history(vec![answer()], kept(&[choice])?).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    turn(&f, "three", Some(&second()), 3).await?;
    assert_eq!(choices(&f)?, [second()]);
    let request = asked(&f, 0)?;
    assert!(!request.contains(WORD) && request.contains(SEAM) && request.contains("three"));
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

/// A run that carries a choice is cut while its model hasn't said a word; with `fresh`, the sandbox that goes on with it
/// has none of the old one's state. What the model got before and after.
async fn cut_in_the_middle(fresh: bool) -> Fallible<(Value, Value)> {
    let silent = Script::new(vec![
        Scripted::Delay(Duration::from_secs(20)),
        Scripted::Text("never said".into()),
    ]);
    let f = Fixture::new(vec![answer(), answer(), silent, answer()]).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    let part = two_turns(&f).await?;
    say(&f, "three", Some(&part), json!({})).await?;
    wait_for(|| f.gateway.model_requests().len() == 3).await?;
    // What is stored is what the next sandbox can know.
    wait_for(|| count(&f, "step.started").is_ok_and(|steps| steps == 3)).await?;
    stop(shutdown, task).await?;
    if fresh {
        let state = f.directory.path().join("state");
        std::fs::remove_dir_all(&state)?;
        std::fs::create_dir(&state)?;
    }
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(2).await?;
    ended(&f, 3).await?;
    assert_eq!(choices(&f)?, [part], "the restart wrote it again");
    assert_eq!(count(&f, "message.user")?, 3);
    let requests = f.gateway.model_requests();
    assert_eq!(requests.len(), 4);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok((
        requests[2].body["messages"].clone(),
        requests[3].body["messages"].clone(),
    ))
}

// TEST: RT-I-101
#[tokio::test]
async fn rt_i_101_a_restart_in_the_middle_of_a_run_gives_the_same_messages() -> TestResult {
    for fresh in [false, true] {
        let (before, after) = cut_in_the_middle(fresh).await?;
        let text = before.to_string();
        assert!(!text.contains(WORD) && text.contains(SEAM), "{text}");
        assert_eq!(after, before, "a new sandbox's state: {fresh}");
    }
    Ok(())
}

// TEST: RT-I-101
/// Between two runs: the new sandbox knows the choice from the journal alone, before any message carries it again.
#[tokio::test]
async fn rt_i_101_a_new_sandbox_follows_a_choice_no_message_repeats() -> TestResult {
    let f = Fixture::new(answers(4)).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    let part = two_turns(&f).await?;
    turn(&f, "three", Some(&part), 3).await?;
    stop(shutdown, task).await?;
    let state = f.directory.path().join("state");
    std::fs::remove_dir_all(&state)?;
    std::fs::create_dir(&state)?;
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(2).await?;
    turn(&f, "four", None, 4).await?;
    let request = asked(&f, 3)?;
    assert!(!request.contains(WORD), "{request}");
    assert_eq!(request.matches(SEAM).count(), 1);
    assert!(request.contains("three") && request.contains("four"));
    assert_eq!(choices(&f)?, [part]);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

/// A choice that reaches past its own event: the journal doesn't hold what it leaves out.
fn unreadable() -> Value {
    json!({"type":"history.left_out","parts":[{"from":8,"through":40}]})
}
/// Why the `nth` run that failed did.
fn failure(f: &Fixture, nth: usize) -> Fallible<Value> {
    Ok(journal(f)?
        .into_iter()
        .filter(|frame| kind(frame) == "run.failed")
        .nth(nth)
        .ok_or("no such failed run")?["event"]
        .clone())
}
/// The run failed for the choice, in words that say so, and nothing went to the model.
fn says_what_it_cannot_read(f: &Fixture, nth: usize) -> TestResult {
    let event = failure(f, nth)?;
    let reason = event["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("left out"), "{event}");
    assert!(!reason.contains(WORD));
    assert!(f.gateway.model_requests().is_empty(), "something was sent");
    Ok(())
}

// TEST: RT-I-102
/// The runtime comes up on such a journal, says so for each message, also after a restart, and is whole again once
/// everything is brought back.
#[tokio::test]
async fn rt_i_102_a_choice_that_cannot_be_read_fails_the_run_and_bringing_back_ends_it()
-> TestResult {
    let f = Fixture::with_history(vec![answer()], kept(&[unreadable()])?).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    turn(&f, "three", None, 3).await?;
    says_what_it_cannot_read(&f, 0)?;
    assert!(!task.is_finished(), "the runtime ended with it");
    stop(shutdown, task).await?;

    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(2).await?;
    turn(&f, "four", None, 4).await?;
    says_what_it_cannot_read(&f, 1)?;

    turn(&f, "five", Some(&json!([])), 5).await?;
    assert_eq!(
        count(&f, "run.failed")?,
        2,
        "still refused after Bring back"
    );
    let request = asked(&f, 0)?;
    for text in [WORD, "three", "four", "five"] {
        assert!(request.contains(text), "{text} isn't in it: {request}");
    }
    assert!(!request.contains(SEAM));
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-102
/// The page tells it by a code of its own and offers to bring everything back: somebody has to act first. A gateway below
/// revision 19 can't read that code. Nothing is sent in either case.
#[tokio::test]
async fn rt_i_102_the_code_is_the_one_its_gateway_can_read() -> TestResult {
    for (revision, code) in [
        (Some(19), "left_out_unreadable"),
        (Some(18), "internal"),
        // A gateway from before it said its revision.
        (None, "internal"),
    ] {
        let f = Fixture::with_history(vec![answer()], kept(&[unreadable()])?).await?;
        let mut session = serde_json::to_value(session()?)?;
        if let Some(revision) = revision {
            session["gateway_revision"] = json!(revision);
        }
        f.gateway.set_session(serde_json::from_value(session)?)?;
        f.gateway.set_bound(true);
        let (shutdown, task) = f.launch()?;
        f.gateway.wait_for_registrations(1).await?;
        turn(&f, "three", None, 3).await?;
        says_what_it_cannot_read(&f, 0)?;
        let event = failure(&f, 0)?;
        assert_eq!(event["code"], code, "a gateway at {revision:?}: {event}");
        if revision == Some(19) {
            assert_eq!(event["failure"], "action_needed", "{event}");
        }
        stop(shutdown, task).await?;
        f.gateway.shutdown().await?;
    }
    Ok(())
}

// TEST: RT-I-102
/// The run was already going when its sandbox went. The next one must not end over it again and again: the run fails with
/// the reason, and the task takes messages.
#[tokio::test]
async fn rt_i_102_a_run_cut_on_such_a_journal_fails_instead_of_ending_every_sandbox() -> TestResult
{
    let more = [
        unreadable(),
        json!({"type":"message.user","text":"three","attachments":[]}),
        json!({"type":"run.started","run_id":"r-3"}),
    ];
    let f = Fixture::with_history(vec![answer()], kept(&more)?).await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    ended(&f, 3).await?;
    says_what_it_cannot_read(&f, 0)?;
    assert_eq!(failure(&f, 0)?["run_id"], "r-3");
    turn(&f, "four", Some(&json!([])), 4).await?;
    assert!(asked(&f, 0)?.contains(WORD));
    assert!(!task.is_finished());
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-102
/// The same when the message itself brings a choice this journal doesn't bear out: never sent whole, never passed over.
#[tokio::test]
async fn rt_i_102_a_message_with_such_a_choice_is_never_sent_with_everything() -> TestResult {
    for wrong in [
        json!([{"from":8,"through":40}]),
        // Not at a message; inside a run.
        json!([{"from":9,"through":14}]),
        json!([{"from":8,"through":12}]),
    ] {
        let f = Fixture::with_history(vec![answer()], kept(&[])?).await?;
        f.gateway.set_bound(true);
        let (shutdown, task) = f.launch()?;
        f.gateway.wait_for_registrations(1).await?;
        turn(&f, "three", Some(&wrong), 3).await?;
        says_what_it_cannot_read(&f, 0)?;
        turn(&f, "four", Some(&second()), 4).await?;
        let request = asked(&f, 0)?;
        assert!(
            !request.contains(WORD) && request.contains("four"),
            "{wrong}"
        );
        assert!(!task.is_finished());
        stop(shutdown, task).await?;
        f.gateway.shutdown().await?;
    }
    Ok(())
}

fn status(code: u16) -> Script {
    Script::new(vec![Scripted::Status {
        code,
        body: r#"{"error":{"message":"no"}}"#.into(),
        retry_after: None,
    }])
}

/// Lets every wait between the provider's attempts pass, until the run has failed.
async fn until_failed(f: &Fixture) -> TestResult {
    for retry in 0.. {
        wait_for(|| {
            count(f, "provider.retry").is_ok_and(|retries| retries > retry)
                || count(f, "run.failed").is_ok_and(|failed| failed == 1)
        })
        .await?;
        if count(f, "run.failed")? == 1 {
            return Ok(());
        }
        let delay = journal(f)?
            .into_iter()
            .filter(|frame| kind(frame) == "provider.retry")
            .nth(retry)
            .and_then(|frame| frame["event"]["delay_ms"].as_u64())
            .map(Duration::from_millis)
            .ok_or("a retry without its delay")?;
        // A refused request goes once more without the tools' own form, at once.
        if !delay.is_zero() {
            wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
            f.clock.advance(delay)?;
        }
    }
    Ok(())
}

// TEST: RT-I-103
/// The content was refused, somebody has to act on the account first, or it passes by itself: the page offers something else
/// for each, a watcher's lines wait after the first two, and only the first names what was read before it.
#[tokio::test]
async fn rt_i_103_a_failed_run_says_what_kind_of_failure_it_was() -> TestResult {
    for (code, failure_is) in [
        (400, "refused"),
        (422, "refused"),
        (401, "action_needed"),
        (403, "action_needed"),
        (404, "action_needed"),
        (503, "passing"),
    ] {
        let f = Fixture::new((0..12).map(|_| status(code)).collect()).await?;
        f.gateway.set_bound(true);
        let (shutdown, task) = f.launch()?;
        f.gateway.wait_for_registrations(1).await?;
        say(&f, "one", None, json!({})).await?;
        until_failed(&f).await?;
        let event = failure(&f, 0)?;
        assert_eq!(event["code"], "provider_error", "{event}");
        assert_eq!(event["failure"], failure_is, "http {code}: {event}");
        stop(shutdown, task).await?;
        f.gateway.shutdown().await?;
    }
    Ok(())
}
