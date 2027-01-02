//! A watcher's report and another task's message are nobody's next words behind a run (ADR-0042; decided on 27 Dec 2026):
//! what waited behind one that failed, was stopped or was taken over stays in its place and goes as the next turn. Before,
//! it was dropped with the person's own waiting messages, and the page could only dismiss it: a watcher's report was lost.
//! - GW-I-676: a watcher's report behind a run that fails, and behind one its person stops.
//! - GW-I-677: another task's message behind the same two.
//! - GW-I-678: a report that waited as its person took over the Desktop goes at the hand-back, with those that came
//!   meanwhile.
//! - GW-I-679: a report its person cancelled, and one of a watcher that was stopped, still never go.
//! - GW-I-693: five reports behind a run whose model is down are five turns, one after the other, each once, then quiet.
//! - GW-I-687: what the person writes after pressing Stop goes before the report that waits, and a second Stop drops none
//!   of it.
//! - GW-I-760: the report whose own run was cut at its time limit isn't sent again, also when a later one goes.
//! - GW-I-761: after such a run nothing starts by itself, however long nobody writes and the watcher says nothing.
//!
//! A person's own words from before such an end are dropped as before (GW-I-130), which each case shows beside it.
#[path = "support/screen_page.rs"]
mod screen_page;
#[path = "support/fixture.rs"]
mod support;

use futures::SinkExt as _;
use screen_page::{bridge, desktop, holder, viewer};
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, runtime::Runtime};
use tokio_tungstenite::tungstenite::Message;
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{
    ClientFrame, ConversationId, ErrorCode, Event, ServerFrame, TurnOrigin, WatcherEndReason,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);
/// What the person wrote while the run went on.
const WORDS: &str = "And then the docs.";

/// How a run ends without its answer.
#[derive(Clone, Copy, Debug)]
enum End {
    /// By its own error.
    Failed,
    /// At its time limit.
    TimeLimit,
    /// By its person's Stop.
    Stopped,
}

/// As the runtime journals it: a run's own events name it on the frame too, which a Take over reads (GW-I-678).
fn event(seq: u64, event: Event) -> ServerFrame {
    let run_id = match &event {
        Event::RunStarted { run_id }
        | Event::RunCompleted { run_id }
        | Event::RunCancelled { run_id, .. }
        | Event::RunFailed { run_id, .. } => Some(run_id.clone()),
        _ => None,
    };
    ServerFrame::Event {
        seq: seq.into(),
        run_id,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

fn wake(seq: u64, watcher: &str, line: &str) -> ServerFrame {
    event(
        seq,
        Event::WatcherWoke {
            watcher: watcher.into(),
            lines: vec![line.into()],
            left_out: 0,
            exit: None,
        },
    )
}

/// The task's run `r-1` goes on (sequence 1).
async fn runs(f: &Fixture, id: &ConversationId, runtime: &mut Runtime) -> TestResult {
    let run_id = "r-1".parse()?;
    runtime
        .send(&event(1, Event::RunStarted { run_id }))
        .await?;
    f.until_sequence(id, 1).await
}

/// The person's message during the run.
async fn says(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    let sent = f
        .action(&path, cookie, Some("words"), &json!({"text": WORDS}))
        .await?;
    assert_eq!(sent.status(), 202);
    Ok(())
}

/// What waits, as the page's list has it.
async fn listed(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<Value>> {
    let path = format!("/api/v1/conversations/{id}/messages/queued");
    let body: Value = f.get(&path, cookie).await?.json().await?;
    Ok(body["items"].as_array().ok_or("items")?.clone())
}

/// Waits until `count` messages are listed.
async fn waits(f: &Fixture, cookie: &str, id: &ConversationId, count: usize) -> Result<Vec<Value>> {
    tokio::time::timeout(support::liveness(), async {
        loop {
            let items = listed(f, cookie, id).await?;
            if items.len() == count {
                return Ok(items);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?
}

/// The run ends at sequence `seq`, first pressed Stop for if that is how.
async fn ends(
    f: &Fixture,
    cookie: &str,
    (id, runtime): (&ConversationId, &mut Runtime),
    (end, seq): (End, u64),
) -> TestResult {
    let run_id = "r-1".parse()?;
    let ended = match end {
        End::Failed => Event::RunFailed {
            run_id,
            code: ErrorCode::Internal,
            reason: "boom".into(),
            provider_message: None,
            too_long: None,
            failure: None,
            provider_code: None,
        },
        End::TimeLimit => Event::RunFailed {
            run_id,
            code: ErrorCode::Budget,
            reason: "budget.wall_clock".into(),
            provider_message: None,
            too_long: None,
            failure: None,
            provider_code: None,
        },
        End::Stopped => {
            let path = format!("/api/v1/conversations/{id}/runs/r-1/cancel");
            let pressed = f.action(&path, cookie, Some("stop"), &json!({})).await?;
            assert_eq!(pressed.status(), 202);
            let ClientFrame::RunCancel { .. } = runtime.action().await? else {
                return Err("expected the run's cancel".into());
            };
            Event::RunCancelled {
                run_id,
                cause: None,
            }
        }
    };
    runtime.send(&event(seq, ended)).await?;
    f.until_sequence(id, seq).await
}

/// The next turn the runtime is given, if one comes: its text and whose it is.
async fn turn(runtime: &mut Runtime) -> Result<Option<(String, Option<TurnOrigin>)>> {
    match runtime.try_action(support::liveness()).await? {
        None => Ok(None),
        Some(ClientFrame::UserMessage { text, origin, .. }) => {
            Ok(Some((text, origin.map(|origin| *origin))))
        }
        Some(other) => Err(format!("expected a turn, got {other:?}").into()),
    }
}

/// The person's own words are dropped with the run, and nothing else is.
async fn only_words_dropped(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    let dropped: Vec<Value> = listed(f, cookie, id)
        .await?
        .into_iter()
        .filter(|item| item["state"] == "dropped")
        .collect();
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(dropped[0]["text"], WORDS);
    Ok(())
}

fn watcher(id: &str) -> TurnOrigin {
    TurnOrigin::Watcher { watcher: id.into() }
}

async fn a_report_stays(pool: PgPool, end: End) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runs(f, &task.id, &mut runtime).await?;
        says(f, &cookie, &task.id).await?;
        runtime
            .send_live(&wake(2, "w1", "Anna: is the shop open?"))
            .await?;
        waits(f, &cookie, &task.id, 2).await?;
        ends(f, &cookie, (&task.id, &mut runtime), (end, 3)).await?;
        let (text, origin) = turn(&mut runtime)
            .await?
            .ok_or_else(|| format!("{end:?}: the watcher's report was lost"))?;
        assert_eq!(origin, Some(watcher("w1")), "{text}");
        assert!(text.contains("Anna: is the shop open?"), "{text}");
        assert!(!text.contains(WORDS), "{text}");
        only_words_dropped(f, &cookie, &task.id).await?;
        assert!(runtime.try_action(QUIET).await?.is_none(), "one turn");
        Ok(())
    })
    .await
}

// TEST: GW-I-676
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_676_a_report_outlives_a_run_that_fails(pool: PgPool) -> TestResult {
    Box::pin(a_report_stays(pool, End::Failed)).await
}

// TEST: GW-I-676
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_676_a_report_outlives_a_run_at_its_time_limit(pool: PgPool) -> TestResult {
    Box::pin(a_report_stays(pool, End::TimeLimit)).await
}

// TEST: GW-I-676
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_676_a_report_outlives_a_run_its_person_stops(pool: PgPool) -> TestResult {
    Box::pin(a_report_stays(pool, End::Stopped)).await
}

// TEST: GW-I-676
/// A sandbox is lost during a run: the word that its watcher ended waits behind that run, resumed in the next sandbox. If
/// the run then fails, nobody else tells the agent that nothing watches any more.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_676_the_word_of_a_lost_sandbox_outlives_the_resumed_run(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        // Timed now: a watcher from before its sandbox would be an earlier one's.
        let now = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?;
        let watches = Event::WatcherStarted {
            watcher: "w1".into(),
            command: "tail -f chat.log".into(),
        };
        let run_id = "r-1".parse()?;
        for (seq, event) in [(1, watches), (2, Event::RunStarted { run_id })] {
            let frame = ServerFrame::Event {
                seq: seq.into(),
                run_id: None,
                step: None,
                ts: now.clone(),
                event,
            };
            runtime.send(&frame).await?;
        }
        f.until_sequence(&task.id, 2).await?;
        f.clock.observed().await?;
        let lost = f.backend.list().await?.pop().ok_or("no sandbox")?;
        f.backend.lose(&lost).await?;
        drop(runtime);
        f.clock.observed().await?;
        waits(f, &cookie, &task.id, 1).await?;

        f.forget_runtime(&task.id)?;
        let mut runtime = f.runtime(&task).await?;
        ends(f, &cookie, (&task.id, &mut runtime), (End::Failed, 3)).await?;
        let (text, origin) = turn(&mut runtime)
            .await?
            .ok_or("the agent was never told that its watcher ended")?;
        assert_eq!(origin, Some(watcher("w1")), "{text}");
        assert!(text.contains("tail -f chat.log"), "{text}");
        Ok(())
    }))
    .await
}

async fn a_task_message_stays(pool: PgPool, end: End) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let chat = f
            .gateway
            .create_for_user(owner.id, "Shop chat", "local")
            .await?;
        let sales = f
            .gateway
            .create_for_user(owner.id, "Sales quotes", "local")
            .await?;
        let mut runtime = f.runtime(&sales).await?;
        runs(f, &sales.id, &mut runtime).await?;
        says(f, &cookie, &sales.id).await?;
        let _sender = f.runtime(&chat).await?;
        let token = f.backend.token(&chat.id).ok_or("no token")?;
        let sent = f
            .client
            .post(f.url(&format!("/runtime/tasks/{}/messages", sales.id)))
            .bearer_auth(token.expose_secret())
            .header("Idempotency-Key", "call-1")
            .json(&json!({"text": "A quote for 3 oak chairs, please.", "attachments": []}))
            .send()
            .await?;
        assert_eq!(sent.status(), 200);
        waits(f, &cookie, &sales.id, 2).await?;
        ends(f, &cookie, (&sales.id, &mut runtime), (end, 2)).await?;
        let (text, origin) = turn(&mut runtime)
            .await?
            .ok_or_else(|| format!("{end:?}: the other task's message was lost"))?;
        assert_eq!(
            origin,
            Some(TurnOrigin::Task {
                task: chat.id.clone(),
                title: "Shop chat".into(),
                hop: 1
            }),
            "{text}"
        );
        assert!(text.contains("3 oak chairs"), "{text}");
        assert!(!text.contains(WORDS), "{text}");
        only_words_dropped(f, &cookie, &sales.id).await?;
        assert!(runtime.try_action(QUIET).await?.is_none(), "one turn");
        Ok(())
    })
    .await
}

// TEST: GW-I-677
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_677_a_task_message_outlives_a_run_that_fails(pool: PgPool) -> TestResult {
    Box::pin(a_task_message_stays(pool, End::Failed)).await
}

// TEST: GW-I-677
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_677_a_task_message_outlives_a_run_at_its_time_limit(pool: PgPool) -> TestResult {
    Box::pin(a_task_message_stays(pool, End::TimeLimit)).await
}

// TEST: GW-I-677
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_677_a_task_message_outlives_a_run_its_person_stops(pool: PgPool) -> TestResult {
    Box::pin(a_task_message_stays(pool, End::Stopped)).await
}

// TEST: GW-I-678
/// The Take over ends the run, as Stop does. What waited stays through it, nothing starts while the person has the
/// Desktop, and at the hand-back both reports go in their order.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_678_a_report_from_before_a_take_over_goes_at_the_hand_back(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        desktop(f, &task.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runs(f, &task.id, &mut runtime).await?;
        let mut page = viewer(f, task.id.as_str(), &cookie, f.origin()).await?;
        let _bridge = bridge(f, &task.id).await?;
        assert_eq!(holder(&mut page).await?, "none");
        says(f, &cookie, &task.id).await?;
        runtime
            .send_live(&wake(2, "w1", "Anna: before the Take over"))
            .await?;
        waits(f, &cookie, &task.id, 2).await?;

        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        let ClientFrame::RunCancel { run_id } = runtime.action().await? else {
            return Err("expected the run's cancel".into());
        };
        runtime
            .send(&event(
                3,
                Event::RunCancelled {
                    run_id,
                    cause: None,
                },
            ))
            .await?;
        f.until_sequence(&task.id, 3).await?;
        runtime
            .send(&ServerFrame::ScreenReset {
                ok: true,
                ready: true,
                kept: false,
            })
            .await?;
        assert_eq!(holder(&mut page).await?, "you");
        runtime.send_live(&wake(4, "w1", "Anna: during it")).await?;
        waits(f, &cookie, &task.id, 3).await?;
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "a turn started while the person had the Desktop"
        );

        // The page closes: the hand-back. One watcher's reports that waited together are one turn (GW-I-423).
        drop(page);
        let (text, origin) = turn(&mut runtime)
            .await?
            .ok_or("no turn at the hand-back")?;
        assert_eq!(origin, Some(watcher("w1")), "{text}");
        let before = text.find("Anna: before the Take over");
        let during = text.find("Anna: during it");
        assert!(
            before.is_some(),
            "the report from before it was lost: {text}"
        );
        assert!(
            during.is_some() && before < during,
            "in their order: {text}"
        );
        only_words_dropped(f, &cookie, &task.id).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-679
/// The other side of the rule, green before it too: a report its person cancelled, and one whose watcher was stopped
/// while it waited, go nowhere when the run fails.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_679_a_cancelled_report_and_a_stopped_watchers_never_go(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runs(f, &task.id, &mut runtime).await?;
        runtime
            .send_live(&wake(2, "w1", "of the stopped one"))
            .await?;
        runtime
            .send_live(&wake(3, "w2", "of the cancelled one"))
            .await?;
        let items = waits(f, &cookie, &task.id, 2).await?;
        let cancelled = items
            .iter()
            .find(|item| item["origin"]["watcher"] == "w2")
            .and_then(|item| item["id"].as_str())
            .ok_or("the second report isn't listed")?;
        let path = format!(
            "/api/v1/conversations/{}/messages/queued/{cancelled}",
            task.id
        );
        let (status, _) =
            support::call(f, reqwest::Method::DELETE, &path, &cookie, (None, None)).await?;
        assert!(status < 300, "{status}");
        let stopped = Event::WatcherEnded {
            watcher: "w1".into(),
            reason: WatcherEndReason::StoppedByPerson,
            status: None,
        };
        runtime.send(&event(4, stopped)).await?;
        f.until_sequence(&task.id, 4).await?;
        ends(f, &cookie, (&task.id, &mut runtime), (End::Failed, 5)).await?;
        assert!(runtime.try_action(QUIET).await?.is_none(), "a turn came");
        Ok(())
    })
    .await
}

/// What the person writes once they pressed Stop.
const AFTER: &str = "Do the price list first.";

/// The runtime runs the turn it was given as `run`, from sequence `seq` on: started and completed.
async fn runs_it(
    f: &Fixture,
    (id, runtime): (&ConversationId, &mut Runtime),
    (run, seq): (&str, u64),
) -> TestResult {
    let run_id: tqa_types::RunId = run.parse()?;
    let started = Event::RunStarted {
        run_id: run_id.clone(),
    };
    runtime.send(&event(seq, started)).await?;
    let completed = Event::RunCompleted { run_id };
    runtime.send(&event(seq + 1, completed)).await?;
    f.until_sequence(id, seq + 1).await
}

/// A report waits, the person presses Stop, `again` a second time after writing, and the run ends: their words, then the
/// report.
async fn words_first(pool: PgPool, again: bool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runs(f, &task.id, &mut runtime).await?;
        runtime
            .send_live(&wake(2, "w1", "Anna: is the shop open?"))
            .await?;
        waits(f, &cookie, &task.id, 1).await?;

        let stop = format!("/api/v1/conversations/{}/runs/r-1/cancel", task.id);
        let pressed = f.action(&stop, &cookie, Some("stop"), &json!({})).await?;
        assert_eq!(pressed.status(), 202);
        let ClientFrame::RunCancel { .. } = runtime.action().await? else {
            return Err("expected the run's cancel".into());
        };
        // The run hasn't ended yet.
        let path = format!("/api/v1/conversations/{}/messages", task.id);
        let sent = f
            .action(&path, &cookie, Some("after"), &json!({"text": AFTER}))
            .await?;
        assert_eq!(sent.status(), 202);
        waits(f, &cookie, &task.id, 2).await?;
        if again {
            let pressed = f.action(&stop, &cookie, Some("stop-2"), &json!({})).await?;
            assert!(!pressed.status().is_server_error(), "{}", pressed.status());
            // It may be passed on to the runtime once more; nothing else comes before the run's end.
            if let Some(other) = runtime.try_action(QUIET).await? {
                assert!(matches!(other, ClientFrame::RunCancel { .. }), "{other:?}");
            }
        }
        let run_id = "r-1".parse()?;
        runtime
            .send(&event(
                3,
                Event::RunCancelled {
                    run_id,
                    cause: None,
                },
            ))
            .await?;
        f.until_sequence(&task.id, 3).await?;

        let (text, origin) = turn(&mut runtime).await?.ok_or("no turn after the Stop")?;
        assert_eq!(
            (text.as_str(), origin),
            (AFTER, None),
            "the person's words go first"
        );
        runs_it(f, (&task.id, &mut runtime), ("r-2", 4)).await?;
        let (text, origin) = turn(&mut runtime)
            .await?
            .ok_or("the watcher's report was lost")?;
        assert_eq!(origin, Some(watcher("w1")), "{text}");
        assert!(text.contains("Anna: is the shop open?"), "{text}");
        Ok(())
    })
    .await
}

// TEST: GW-I-687
/// "What you write after pressing Stop goes to the agent next", as the guide says.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_687_words_after_a_stop_go_before_the_report(pool: PgPool) -> TestResult {
    Box::pin(words_first(pool, false)).await
}

// TEST: GW-I-687
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_687_a_second_stop_drops_no_words_from_after_the_first(pool: PgPool) -> TestResult {
    Box::pin(words_first(pool, true)).await
}

// TEST: GW-I-693
/// Each report that waited is one turn, and a run that fails on it neither brings it back nor takes the others along. The
/// hourly bound holds: the wake past it says so once, and the next one is nothing.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_693_five_reports_and_a_model_that_is_down_are_five_failed_runs(
    pool: PgPool,
) -> TestResult {
    let config = "[tasks]\nwatcher_wakes_per_hour = 5\n";
    Box::pin(support::run_configured(pool, None, config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        runs(f, &task.id, &mut runtime).await?;
        // Of five watchers: one watcher's reports that wait together are one turn.
        let lines = ["one", "two", "three", "four", "five"];
        for (seq, line) in (2..).zip(lines) {
            let report = wake(seq, &format!("w{}", seq - 1), &format!("report {line}"));
            runtime.send_live(&report).await?;
        }
        waits(f, &cookie, &task.id, 5).await?;
        ends(f, &cookie, (&task.id, &mut runtime), (End::Failed, 7)).await?;
        let mut seq = 8;
        for (at, line) in lines.iter().enumerate() {
            let (text, _) = turn(&mut runtime)
                .await?
                .ok_or_else(|| format!("report {line} was lost"))?;
            assert!(text.contains(&format!("report {line}")), "{text}");
            assert_eq!(
                text.matches("report ").count(),
                1,
                "one report a turn: {text}"
            );
            let left = lines.len() - at - 1;
            let waiting = still_waiting(f, &cookie, &task.id).await?;
            assert_eq!(waiting, left, "what waits after report {line}");
            fails(f, (&task.id, &mut runtime), (&format!("r-{seq}"), seq)).await?;
            seq += 2;
        }
        assert!(runtime.try_action(QUIET).await?.is_none(), "a sixth turn");
        assert_eq!(still_waiting(f, &cookie, &task.id).await?, 0);

        // Past the hour's five.
        runtime.send_live(&wake(seq, "w6", "report six")).await?;
        let (text, _) = turn(&mut runtime).await?.ok_or("no word of the bound")?;
        assert!(text.contains("5 times in the last hour"), "{text}");
        fails(f, (&task.id, &mut runtime), (&format!("r-{seq}"), seq + 1)).await?;
        runtime
            .send_live(&wake(seq + 3, "w7", "report seven"))
            .await?;
        assert!(runtime.try_action(QUIET).await?.is_none(), "past the bound");
        Ok(())
    }))
    .await
}

/// How many turns still wait, of the listed ones: those that went stay in the list as sent for a while, and none may be
/// dropped.
async fn still_waiting(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<usize> {
    let items = listed(f, cookie, id).await?;
    if let Some(item) = items.iter().find(|item| item["state"] == "dropped") {
        return Err(format!("dropped: {item}").into());
    }
    Ok(items.iter().filter(|item| item["state"] == "held").count())
}

/// The runtime runs the turn it was given as `run`, from sequence `seq` on, and its model can't be reached.
async fn fails(
    f: &Fixture,
    (id, runtime): (&ConversationId, &mut Runtime),
    (run, seq): (&str, u64),
) -> TestResult {
    let run_id: tqa_types::RunId = run.parse()?;
    let started = Event::RunStarted {
        run_id: run_id.clone(),
    };
    runtime.send(&event(seq, started)).await?;
    let failed = Event::RunFailed {
        run_id,
        code: ErrorCode::ProviderError,
        reason: "connect".into(),
        provider_message: None,
        too_long: None,
        failure: None,
        provider_code: None,
    };
    runtime.send(&event(seq + 1, failed)).await?;
    f.until_sequence(id, seq + 1).await
}

/// A task whose watcher `w1` runs, and whose report "the first order" started run `r-1`: sequences 1 to 3.
async fn a_report_s_run(f: &Fixture, id: &ConversationId, runtime: &mut Runtime) -> TestResult {
    // Timed now: a watcher from before its sandbox would be an earlier one's, and wouldn't keep it.
    let now =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    runtime
        .send(&ServerFrame::Event {
            seq: 1.into(),
            run_id: None,
            step: None,
            ts: now,
            event: Event::WatcherStarted {
                watcher: "w1".into(),
                command: "tail -f orders.log".into(),
            },
        })
        .await?;
    runtime.send_live(&wake(2, "w1", "the first order")).await?;
    let (text, origin) = turn(runtime).await?.ok_or("the report started no run")?;
    assert_eq!(origin, Some(watcher("w1")), "{text}");
    assert!(text.contains("the first order"), "{text}");
    let run_id = "r-1".parse()?;
    runtime
        .send(&event(3, Event::RunStarted { run_id }))
        .await?;
    f.until_sequence(id, 3).await
}

// TEST: GW-I-760
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_760_the_report_of_a_run_cut_at_its_limit_is_not_sent_twice(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        a_report_s_run(f, &task.id, &mut runtime).await?;
        runtime
            .send_live(&wake(4, "w1", "the second order"))
            .await?;
        f.until_sequence(&task.id, 4).await?;
        ends(f, &cookie, (&task.id, &mut runtime), (End::TimeLimit, 5)).await?;
        let (text, origin) = turn(&mut runtime)
            .await?
            .ok_or("the second report was lost")?;
        assert_eq!(origin, Some(watcher("w1")), "{text}");
        assert!(text.contains("the second order"), "{text}");
        assert!(!text.contains("the first order"), "sent twice: {text}");
        runs_it(f, (&task.id, &mut runtime), ("r-2", 6)).await?;
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "a run that ended well brought the cut one's report back"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-761
/// A lead or a channel's agent is woken again after a failure, with pauses of up to 15 minutes. A plain task with a
/// watcher isn't: it doesn't keep trying by itself (decided on 29 Dec 2026). What the person writes then goes, alone.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_761_after_a_run_cut_at_its_limit_nothing_starts_by_itself(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        a_report_s_run(f, &task.id, &mut runtime).await?;
        ends(f, &cookie, (&task.id, &mut runtime), (End::TimeLimit, 4)).await?;
        assert!(runtime.try_action(QUIET).await?.is_none(), "at once");
        // Past the longest pause, minute by minute, so that the link's pings are answered on the way.
        for minute in 1..=20 {
            f.clock.advance(Duration::from_mins(1));
            let came = runtime.try_action(Duration::from_millis(100)).await?;
            assert!(came.is_none(), "after {minute} min: {came:?}");
        }
        says(f, &cookie, &task.id).await?;
        let (text, origin) = turn(&mut runtime).await?.ok_or("the person's words")?;
        assert_eq!((text.as_str(), origin), (WORDS, None));
        Ok(())
    }))
    .await
}
