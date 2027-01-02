//! A watcher's lines wait behind a run whose content was refused (ADR-0048 section 14, which amends ADR-0042).
//! - GW-I-596: after such a run they wait, are listed, and go together once a run has ended well or the person says so.
//!   After any other failure nothing waits and nothing is tried again by itself: the next line is the next turn (decided on
//!   29 Dec 2026). A person's message never waits behind them.
//! - GW-I-581: going on from an earlier point isn't refused for them, and lets them go, after the choice.
#[path = "support/left_out.rs"]
mod left_out;
#[path = "support/fixture.rs"]
mod support;

use left_out::{Result, Seen, event, given, leave_out, part, send};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::ConversationId;
use uuid::Uuid;

/// Long enough for the gateway to have handed over a turn it was going to hand over.
const QUIET: Duration = Duration::from_secs(1);

/// The task's next event.
async fn next(f: &Fixture, id: &ConversationId) -> Result<u64> {
    let last: Option<i64> =
        sqlx::query_scalar("SELECT MAX(seq) FROM events WHERE conversation_id=$1")
            .bind(Uuid::parse_str(id.as_str())?)
            .fetch_one(&f.pool)
            .await?;
    Ok(u64::try_from(last.unwrap_or(0))? + 1)
}

async fn journals(
    f: &Fixture,
    runtime: &mut Runtime,
    id: &ConversationId,
    whats: &[Value],
) -> TestResult {
    let first = next(f, id).await?;
    for (seq, what) in (first..).zip(whats) {
        runtime.send_live(&event(seq, what)?).await?;
        f.until_sequence(id, seq).await?;
    }
    Ok(())
}

/// The task's watcher `w1` prints a line.
async fn prints(f: &Fixture, runtime: &mut Runtime, id: &ConversationId, line: &str) -> TestResult {
    let woke = json!({"type":"watcher.woke","watcher":"w1","lines":[line],"left_out":0});
    journals(f, runtime, id, &[woke]).await
}

/// The runtime takes its next turn; its text and what it says is left out. The run is begun and not ended.
async fn begins(
    f: &Fixture,
    runtime: &mut Runtime,
    id: &ConversationId,
) -> Result<(String, Value)> {
    let frame = serde_json::to_value(runtime.action().await?)?;
    assert_eq!(frame["type"], "user.message", "{frame}");
    let text = frame["text"].as_str().ok_or("text")?.to_owned();
    let run = format!("r-{}", next(f, id).await?);
    journals(
        f,
        runtime,
        id,
        &[
            json!({"type":"message.user","text":text,"attachments":[]}),
            json!({"type":"run.started","run_id":run}),
        ],
    )
    .await?;
    Ok((text, frame["left_out"].clone()))
}

/// The run that began last.
async fn going(f: &Fixture, id: &ConversationId) -> Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT run_id FROM events WHERE conversation_id=$1 AND lifecycle='run.started' ORDER BY seq DESC LIMIT 1",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

/// The run that goes fails, as a failure of `kind`; an older runtime's doesn't say.
async fn fails(
    f: &Fixture,
    runtime: &mut Runtime,
    id: &ConversationId,
    kind: Option<&str>,
) -> TestResult {
    let run = going(f, id).await?;
    let mut failed =
        json!({"type":"run.failed","run_id":run,"code":"provider_error","reason":"http 400"});
    if let Some(kind) = kind {
        failed["failure"] = json!(kind);
    }
    journals(f, runtime, id, &[failed]).await
}

/// What the task's list says of the lines that wait: their texts, and how many there are.
async fn waiting(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<(Vec<String>, Value)> {
    let path = format!("/api/v1/conversations/{id}/messages/queued");
    let (status, list) = support::call(f, Method::GET, &path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{list}");
    // Beside the messages, never among them: a page of 18.6 refuses the whole list at a state it doesn't know.
    let items = list["items"].as_array().ok_or("items")?;
    assert!(
        items.iter().all(|item| item["state"] != "waiting"),
        "{list}"
    );
    let mut lines = list["waiting_lines"].clone();
    let texts = match lines
        .as_object_mut()
        .and_then(|lines| lines.remove("items"))
    {
        None => Vec::new(),
        Some(items) => items
            .as_array()
            .ok_or("items")?
            .iter()
            .map(|item| {
                assert_eq!(item["state"], "waiting", "{item}");
                item["text"].as_str().unwrap_or_default().to_owned()
            })
            .collect(),
    };
    Ok((texts, lines))
}

/// Until `count` lines wait; what the list says of them.
async fn until_waiting(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    count: usize,
) -> Result<(Vec<String>, Value)> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    loop {
        let (texts, said) = waiting(f, cookie, id).await?;
        if texts.len() == count {
            return Ok((texts, said));
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "never {count} waiting: {texts:?}, {said}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A task of the administrator's whose run on the watcher's line "one" has failed as `kind`.
async fn failed_on_a_line(
    f: &Fixture,
    kind: Option<&str>,
) -> Result<(String, ConversationId, Runtime)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&task).await?;
    prints(f, &mut runtime, &task.id, "one").await?;
    let (text, _) = begins(f, &mut runtime, &task.id).await?;
    assert!(text.contains("one"), "{text}");
    fails(f, &mut runtime, &task.id, kind).await?;
    Ok((cookie, task.id, runtime))
}

async fn quiet(runtime: &mut Runtime, why: &str) -> TestResult {
    if let Some(action) = runtime.try_action(QUIET).await? {
        return Err(format!("{why}: {action:?}").into());
    }
    Ok(())
}

async fn says(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    (what, body): (&str, Value),
) -> Result<u16> {
    let path = format!("/api/v1/conversations/{id}/watchers/lines/{what}");
    Ok(
        support::call(f, Method::POST, &path, cookie, (Some(body), None))
            .await?
            .0,
    )
}

// TEST: GW-I-596
/// The provider refuses what a watcher printed. Until 18.7.0 every further line started a run that was refused as well.
/// Now they wait: a person's message goes ahead of them, its own refusal doesn't let them go, and after a run that ends
/// well they go as one turn, in order.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_596_lines_wait_after_a_refusal_until_a_run_ends_well(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = failed_on_a_line(f, Some("refused")).await?;
        prints(f, &mut runtime, &id, "two").await?;
        prints(f, &mut runtime, &id, "three").await?;
        quiet(&mut runtime, "a line woke a refused task").await?;
        let (texts, said) = until_waiting(f, &cookie, &id, 2).await?;
        assert!(
            texts[0].contains("two") && texts[1].contains("three"),
            "{texts:?}"
        );
        assert_eq!(said, json!({"count": 2}));

        send(f, &cookie, &id, "What is it?").await?;
        assert_eq!(begins(f, &mut runtime, &id).await?.0, "What is it?");
        fails(f, &mut runtime, &id, Some("refused")).await?;
        quiet(&mut runtime, "a person's refused message let the lines go").await?;
        send(f, &cookie, &id, "Go on.").await?;
        assert_eq!(given(f, &mut runtime, &id).await?.0, "Go on.");
        let (text, _) = begins(f, &mut runtime, &id).await?;
        let (two, three) = (text.find("two"), text.find("three"));
        assert!(two.is_some() && two < three, "{text}");
        assert_eq!(waiting(f, &cookie, &id).await?, (Vec::new(), Value::Null));
        Ok(())
    })
    .await
}

// TEST: GW-I-596
/// Lines that came in while the run went whose content was then refused wait with the others: they were dropped until 18.7.0. A person's
/// own message behind that run is dropped as before, with Send again (GW-I-130).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_596_lines_behind_a_failing_run_are_not_dropped(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        send(f, &cookie, &task.id, "Watch the chat").await?;
        begins(f, &mut runtime, &task.id).await?;
        prints(f, &mut runtime, &task.id, "one").await?;
        send(f, &cookie, &task.id, "And be short").await?;
        fails(f, &mut runtime, &task.id, Some("refused")).await?;
        let (texts, _) = until_waiting(f, &cookie, &task.id, 1).await?;
        assert!(texts[0].contains("one"), "{texts:?}");
        quiet(&mut runtime, "something went out by itself").await?;
        let path = format!("/api/v1/conversations/{}/messages/queued", task.id);
        let (_, list) = support::call(f, Method::GET, &path, &cookie, (None, None)).await?;
        let mine = list["items"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["text"] == "And be short"))
            .ok_or("the person's message is gone")?;
        assert_eq!(
            (&mine["state"], &mine["reason"]),
            (&json!("dropped"), &json!("run_failed"))
        );
        send(f, &cookie, &task.id, "Go on.").await?;
        assert_eq!(given(f, &mut runtime, &task.id).await?.0, "Go on.");
        assert!(begins(f, &mut runtime, &task.id).await?.0.contains("one"));
        Ok(())
    })
    .await
}

// TEST: GW-I-596
/// The model's server refuses this server's address twice, then lets it in: the third line is answered without anybody. So
/// it is after an outage, and after a failure of which an older runtime doesn't say what it was. Nothing is tried again by
/// itself in between.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_596_after_any_other_failure_the_next_line_goes_at_once(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = failed_on_a_line(f, Some("action_needed")).await?;
        for (line, kind) in [
            ("two", Some("action_needed")),
            ("three", None),
            ("four", Some("passing")),
        ] {
            quiet(&mut runtime, "something was tried again by itself").await?;
            prints(f, &mut runtime, &id, line).await?;
            let (text, _) = begins(f, &mut runtime, &id).await?;
            assert!(text.contains(line), "{text}");
            fails(f, &mut runtime, &id, kind).await?;
        }
        prints(f, &mut runtime, &id, "five").await?;
        assert!(given(f, &mut runtime, &id).await?.0.contains("five"));
        assert_eq!(waiting(f, &cookie, &id).await?, (Vec::new(), Value::Null));
        Ok(())
    })
    .await
}

// TEST: GW-I-596
/// The sandbox has gone meanwhile, and the gateway was started again: the line still waits, once, starts no sandbox, and
/// goes to a new one when its person sends it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_596_lines_outlive_the_sandbox_and_the_gateway(pool: PgPool) -> TestResult {
    support::run_restarting(pool, async |f| {
        let (cookie, id, mut runtime) = failed_on_a_line(f, Some("refused")).await?;
        prints(f, &mut runtime, &id, "two").await?;
        until_waiting(f, &cookie, &id, 1).await?;
        // Stopped by an administrator: one that is lost is replaced at once, line or no line.
        let path = format!("/api/v1/admin/sandboxes/{id}/stop");
        let (status, answer) = support::call(
            f,
            Method::POST,
            &path,
            &cookie,
            (Some(json!({})), Some("stop")),
        )
        .await?;
        assert!((200..300).contains(&status), "{status} {answer}");
        let deadline = tokio::time::Instant::now() + support::liveness();
        while !f.backend.list().await?.is_empty() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "a line that waits keeps the sandbox"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        drop(runtime);
        f.restart().await?;
        let (_, cookie) = f.login("admin@example.invalid").await?;
        let made = f.backend.creates.load(Ordering::SeqCst);
        tokio::time::sleep(QUIET * 5).await;
        assert_eq!(
            f.backend.creates.load(Ordering::SeqCst),
            made,
            "a sandbox for a line that waits"
        );
        assert_eq!(waiting(f, &cookie, &id).await?.0.len(), 1);

        assert_eq!(says(f, &cookie, &id, ("send", json!({}))).await?, 204);
        let deadline = tokio::time::Instant::now() + support::liveness();
        while f.backend.creates.load(Ordering::SeqCst) == made {
            assert!(
                tokio::time::Instant::now() < deadline,
                "no sandbox for the line"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        f.forget_runtime(&id)?;
        let mut runtime = f.runtime_of_sandbox(&id).await?;
        let (text, _) = begins(f, &mut runtime, &id).await?;
        assert!(text.contains("two"), "{text}");
        assert!(waiting(f, &cookie, &id).await?.0.is_empty());
        Ok(())
    })
    .await
}

// TEST: GW-I-596
/// A busy chat over a night: what goes is at most one turn, the newest lines, and it says how many older ones don't.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_596_the_newest_go_as_one_turn_that_says_what_is_left_out(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = failed_on_a_line(f, Some("refused")).await?;
        // 40 reports of about 3 KiB: more than one turn takes, and within the hour's limit of 60.
        for n in 1..=40 {
            let lines: Vec<String> = (0..3)
                .map(|_| format!("{n}: {}", "x".repeat(1000)))
                .collect();
            let woke = json!({"type":"watcher.woke","watcher":"w1","lines":lines,"left_out":0});
            journals(f, &mut runtime, &id, &[woke]).await?;
        }
        assert_eq!(until_waiting(f, &cookie, &id, 40).await?.1["count"], 40);
        assert_eq!(says(f, &cookie, &id, ("send", json!({}))).await?, 204);
        let (text, _) = begins(f, &mut runtime, &id).await?;
        assert!(text.len() <= tqa_types::MAX_USER_MESSAGE_BYTES);
        let reports = text.matches("printed this").count();
        assert!((15..40).contains(&reports), "{reports}");
        let left = 40 - reports;
        assert!(
            text.starts_with("Older reports of your watchers"),
            "{}",
            &text[..200]
        );
        assert!(
            text[..200].contains(&format!(": {left}.")),
            "{}",
            &text[..200]
        );
        assert!(text.contains("\n40: x") && !text.contains("\n1: x"));
        journals(
            f,
            &mut runtime,
            &id,
            &[json!({"type":"run.completed","run_id":going(f, &id).await?})],
        )
        .await?;
        quiet(&mut runtime, "a second turn of older lines").await?;
        assert_eq!(waiting(f, &cookie, &id).await?.1, Value::Null);
        Ok(())
    })
    .await
}

// TEST: GW-I-596
/// The task's person sends the lines, or throws away those they have seen; one that came since stays. Nobody else may.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_596_the_person_sends_them_or_throws_them_away(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = failed_on_a_line(f, Some("refused")).await?;
        prints(f, &mut runtime, &id, "two").await?;
        until_waiting(f, &cookie, &id, 1).await?;
        let path = format!("/api/v1/conversations/{id}/messages/queued");
        let (_, list) = support::call(f, Method::GET, &path, &cookie, (None, None)).await?;
        let seen = list["waiting_lines"]["items"]
            .as_array()
            .and_then(|items| items.last())
            .ok_or("the line")?["id"]
            .clone();
        prints(f, &mut runtime, &id, "three").await?;
        until_waiting(f, &cookie, &id, 2).await?;

        let (_, other) = f.member("ben@example.invalid").await?;
        for what in [("send", json!({})), ("drop", json!({"through": seen}))] {
            assert_eq!(says(f, &other, &id, what).await?, 403);
        }
        assert_eq!(
            says(f, &cookie, &id, ("drop", json!({}))).await?,
            400,
            "it says what was seen"
        );
        assert_eq!(
            says(f, &cookie, &id, ("drop", json!({"through": seen}))).await?,
            204
        );
        let (texts, _) = until_waiting(f, &cookie, &id, 1).await?;
        assert!(texts[0].contains("three"), "{texts:?}");
        quiet(&mut runtime, "throwing away sent something").await?;

        assert_eq!(says(f, &cookie, &id, ("send", json!({}))).await?, 204);
        let (text, _) = begins(f, &mut runtime, &id).await?;
        assert!(text.contains("three") && !text.contains("two"), "{text}");
        // Refused again: what comes next waits again, and what was sent isn't sent twice.
        fails(f, &mut runtime, &id, Some("refused")).await?;
        prints(f, &mut runtime, &id, "four").await?;
        quiet(&mut runtime, "one press sent more than what waited").await?;
        assert_eq!(until_waiting(f, &cookie, &id, 1).await?.1["count"], 1);
        // With nothing waiting, both presses do nothing.
        assert_eq!(says(f, &cookie, &id, ("send", json!({}))).await?, 204);
        begins(f, &mut runtime, &id).await?;
        assert_eq!(says(f, &cookie, &id, ("send", json!({}))).await?, 204);
        Ok(())
    })
    .await
}

// TEST: GW-I-596
/// A Stop is no failure and no good end: a watcher wakes the task after it as before, and lines that wait since a refusal
/// still do. Stopping the watcher throws its waiting lines away (GW-I-423).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_596_a_stop_changes_nothing_and_stopped_watchers_lines_go(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let id = &task.id;
        let mut runtime = f.runtime(&task).await?;
        send(f, &cookie, id, "Watch").await?;
        begins(f, &mut runtime, id).await?;
        let stopped = json!({"type":"run.cancelled","run_id":going(f, id).await?});
        journals(f, &mut runtime, id, &[stopped]).await?;
        prints(f, &mut runtime, id, "one").await?;
        assert!(
            begins(f, &mut runtime, id).await?.0.contains("one"),
            "after a Stop"
        );

        fails(f, &mut runtime, id, Some("refused")).await?;
        prints(f, &mut runtime, id, "two").await?;
        until_waiting(f, &cookie, id, 1).await?;
        send(f, &cookie, id, "Go on.").await?;
        begins(f, &mut runtime, id).await?;
        let stopped = json!({"type":"run.cancelled","run_id":going(f, id).await?});
        journals(f, &mut runtime, id, &[stopped]).await?;
        quiet(&mut runtime, "a Stop let the lines go").await?;
        assert_eq!(waiting(f, &cookie, id).await?.0.len(), 1);

        let gone = json!({"type":"watcher.ended","watcher":"w1","reason":"stopped_by_person"});
        journals(f, &mut runtime, id, &[gone]).await?;
        until_waiting(f, &cookie, id, 0).await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-581
/// Overnight a line was refused and newer ones wait. In the morning the person goes back to before it, and types nothing:
/// the lines don't stand in the way, the choice is kept first, and they go with it. From then on the refused run no
/// longer counts, so the next line goes at once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_581_going_back_lets_the_waiting_lines_go(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let id = &task.id;
        let mut runtime = f.runtime(&task).await?;
        send(f, &cookie, id, "Watch the chat").await?;
        given(f, &mut runtime, id).await?;
        // The line at 4, its message at 5, its run to 7.
        prints(f, &mut runtime, id, "bad words").await?;
        begins(f, &mut runtime, id).await?;
        fails(f, &mut runtime, id, Some("refused")).await?;
        prints(f, &mut runtime, id, "a new order").await?;
        until_waiting(f, &cookie, id, 1).await?;

        let last = next(f, id).await? - 1;
        let chosen = leave_out(f, &cookie, id, 5, &Seen::new(last)).await?;
        let now = json!([part(5, last)]);
        assert_eq!((chosen.0, &chosen.1["left_out"]), (200, &now));
        let (text, left_out) = begins(f, &mut runtime, id).await?;
        assert!(
            text.contains("a new order") && !text.contains("bad words"),
            "{text}"
        );
        assert_eq!(left_out, now, "the choice comes first");
        journals(
            f,
            &mut runtime,
            id,
            &[json!({"type":"run.cancelled","run_id":going(f, id).await?})],
        )
        .await?;
        prints(f, &mut runtime, id, "another order").await?;
        assert!(
            begins(f, &mut runtime, id)
                .await?
                .0
                .contains("another order")
        );
        Ok(())
    })
    .await
}

/// The task's sandbox goes, as an administrator stops it: one that is lost is replaced at once, line or no line.
async fn put_to_rest(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    let path = format!("/api/v1/admin/sandboxes/{id}/stop");
    let stop = (Some(json!({})), Some("stop"));
    let (status, answer) = support::call(f, Method::POST, &path, cookie, stop).await?;
    assert!((200..300).contains(&status), "{status} {answer}");
    let deadline = tokio::time::Instant::now() + support::liveness();
    while !f.backend.list().await?.is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "a line that waits keeps the sandbox"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}
/// Until the task has a sandbox anew; its runtime.
async fn started_again(f: &Fixture, id: &ConversationId, made: usize) -> Result<Runtime> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    while f.backend.creates.load(Ordering::SeqCst) == made {
        if tokio::time::Instant::now() > deadline {
            return Err("no sandbox is started".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    f.forget_runtime(id)?;
    f.runtime_of_sandbox(id).await
}
async fn workspace_is(f: &Fixture, id: &ConversationId, state: &str) -> TestResult {
    sqlx::query("UPDATE workspaces SET state=$2 WHERE id=(SELECT workspace_id FROM conversations WHERE id=$1)")
        .bind(uuid::Uuid::parse_str(id.as_str())?)
        .bind(state)
        .execute(&f.pool)
        .await?;
    Ok(())
}

// TEST: GW-I-739
/// The person goes back while the lines can't go: the choice is kept, and the lines are looked at again by themselves, though
/// the task has no sandbox whose worker would do it (found by a review on 29 Dec 2026: they waited for a press or a restart).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_739_lines_that_cannot_go_with_the_choice_go_soon_after(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        // The line at 1, its message at 2.
        let (cookie, id, mut runtime) = failed_on_a_line(f, Some("refused")).await?;
        prints(f, &mut runtime, &id, "a new order").await?;
        until_waiting(f, &cookie, &id, 1).await?;
        put_to_rest(f, &cookie, &id).await?;
        drop(runtime);
        let made = f.backend.creates.load(Ordering::SeqCst);

        workspace_is(f, &id, "forking").await?;
        let last = next(f, &id).await? - 1;
        let chosen = leave_out(f, &cookie, &id, 2, &Seen::new(last)).await?;
        assert_eq!(chosen.0, 200, "{}", chosen.1);
        assert_eq!(waiting(f, &cookie, &id).await?.0.len(), 1, "control");
        workspace_is(f, &id, "ready").await?;
        let mut runtime = started_again(f, &id, made).await?;
        let (text, left_out) = begins(f, &mut runtime, &id).await?;
        assert!(text.contains("a new order"), "{text}");
        assert_eq!(left_out, json!([part(2, last)]));
        assert!(waiting(f, &cookie, &id).await?.0.is_empty());
        Ok(())
    })
    .await
}

// TEST: GW-I-742
/// Lines still wait though nothing keeps them any more, as after a gateway that ended in the middle of going back. The person
/// writes: their message is the first turn, and the lines come behind it, one turn for each watcher.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_742_a_persons_message_goes_before_old_lines(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = failed_on_a_line(f, Some("refused")).await?;
        prints(f, &mut runtime, &id, "a new order").await?;
        let other = json!({"type":"watcher.woke","watcher":"w2","lines":["a parcel"],"left_out":0});
        journals(f, &mut runtime, &id, &[other]).await?;
        until_waiting(f, &cookie, &id, 2).await?;
        put_to_rest(f, &cookie, &id).await?;
        drop(runtime);
        let made = f.backend.creates.load(Ordering::SeqCst);
        let last = next(f, &id).await? - 1;
        sqlx::query("UPDATE conversations SET left_out=$2 WHERE id=$1")
            .bind(uuid::Uuid::parse_str(id.as_str())?)
            .bind(json!([part(2, last)]))
            .execute(&f.pool)
            .await?;

        send(f, &cookie, &id, "What is new?").await?;
        let mut runtime = started_again(f, &id, made).await?;
        for wanted in ["What is new?", "a new order", "a parcel"] {
            let (text, _) = begins(f, &mut runtime, &id).await?;
            assert!(text.contains(wanted), "{wanted}: {text}");
            let run = going(f, &id).await?;
            let end = json!({"type":"run.completed","run_id":run});
            journals(f, &mut runtime, &id, &[end]).await?;
        }
        assert!(waiting(f, &cookie, &id).await?.0.is_empty());
        Ok(())
    })
    .await
}
