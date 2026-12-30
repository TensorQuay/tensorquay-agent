//! Who may go on from an earlier point of a task, when it is refused, and what it changes (ADR-0048, sections 4 to 7, 16). What the question counts
//! and what a program gets is in `left_out_asked.rs`.
//! - GW-I-578: refused while something runs, waits, is new or has no answer yet; bringing back too.
//! - GW-I-579: two tabs, and the same press twice.
//! - GW-I-583: agent teams. **Waits for the Product Owner's third answer** (going back to before a lead's helpers).
//! - GW-I-597: 64 parts and one more.
#[path = "support/left_out.rs"]
mod left_out;
#[path = "support/fixture.rs"]
mod support;
#[path = "support/take_over.rs"]
mod take_over;

use left_out::{
    Result, Seen, bring_back, event, given, kept, leave_out, part, refusal, send, three_turns,
    turns,
};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::{ConversationId, ServerFrame};
use uuid::Uuid;

/// The refusals by their codes, in one place.
const RUNS: (u16, &str) = (409, "run_active");
const WAITS: (u16, &str) = (409, "message_waiting");
const NEW: (u16, &str) = (409, "history_changed");
const UNANSWERED: (u16, &str) = (409, "message_unanswered");
const HELPERS: (u16, &str) = (409, "helpers_started");
const TOO_MANY: (u16, &str) = (409, "too_many_left_out");

/// Both ways are refused as `why`, and what was kept stays.
async fn both_refused(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    seen: &Seen,
    why: (u16, &str),
) -> TestResult {
    let before = kept(f, id).await?;
    let chosen = leave_out(f, cookie, id, 4, seen).await?;
    assert_eq!(refusal(&chosen), why, "a point: {chosen:?}");
    let back = bring_back(f, cookie, id, None, seen).await?;
    assert_eq!(refusal(&back), why, "bringing back: {back:?}");
    assert_eq!(kept(f, id).await?, before, "a refusal changed it");
    Ok(())
}

// TEST: GW-I-578
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_578_refused_while_a_run_goes_until_it_has_ended(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        let chosen = leave_out(f, &cookie, &id, 7, &Seen::new(9)).await?;
        assert_eq!(chosen.0, 200, "{chosen:?}");
        let now = json!([part(7, 9)]);
        for (seq, what) in [
            (10, json!({"type":"history.left_out","parts":now})),
            (
                11,
                json!({"type":"message.user","text":"four","attachments":[]}),
            ),
            (12, json!({"type":"run.started","run_id":"r-11"})),
        ] {
            runtime.send(&event(seq, &what)?).await?;
        }
        f.until_sequence(&id, 12).await?;
        both_refused(f, &cookie, &id, &Seen::with(12, now.clone()), RUNS).await?;
        // Stop is pressed: the run goes on until the runtime says that it has ended.
        let path = format!("/api/v1/conversations/{id}/runs/r-11/cancel");
        let stop = f.action(&path, &cookie, Some("stop"), &json!({})).await?;
        assert_eq!(stop.status(), 202);
        both_refused(f, &cookie, &id, &Seen::with(12, now.clone()), RUNS).await?;
        runtime
            .send(&event(
                13,
                &json!({"type":"run.cancelled","run_id":"r-11"}),
            )?)
            .await?;
        f.until_sequence(&id, 13).await?;
        let answer = leave_out(f, &cookie, &id, 4, &Seen::with(13, now)).await?;
        assert_eq!(
            (answer.0, &answer.1["left_out"]),
            (200, &json!([part(4, 13)]))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-578
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_578_refused_when_something_new_has_happened(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        // The question was open while a watcher's turn came and went.
        turns(f, &mut runtime, &cookie, &id, &["meanwhile"]).await?;
        both_refused(f, &cookie, &id, &Seen::new(9), NEW).await?;
        // A page can't have seen what isn't there either.
        both_refused(f, &cookie, &id, &Seen::new(13), NEW).await?;
        let answer = leave_out(f, &cookie, &id, 4, &Seen::new(12)).await?;
        assert_eq!(
            (answer.0, &answer.1["left_out"]),
            (200, &json!([part(4, 12)]))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-578
/// A message waits: its sandbox isn't linked. Once it has gone out and is answered, nothing waits any more.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_578_refused_while_a_message_waits(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, runtime) = three_turns(f).await?;
        drop(runtime);
        f.until_unlinked(&id).await?;
        send(f, &cookie, &id, "four").await?;
        both_refused(f, &cookie, &id, &Seen::new(9), WAITS).await?;
        let mut runtime = f.runtime_for(&id).await?;
        assert_eq!(given(f, &mut runtime, &id).await?.0, "four");
        let answer = leave_out(f, &cookie, &id, 4, &Seen::new(12)).await?;
        assert_eq!(answer.0, 200, "{answer:?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-578
/// The journal ends in a message that no run was started for: its sandbox was lost right after it had taken it. The next
/// runtime starts that run by itself, with the choice the journal holds by then, so a new one would come too late for it.
/// It is refused until the message has its answer.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_578_refused_until_the_last_message_has_its_answer(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        send(f, &cookie, &id, "four").await?;
        runtime.action().await?;
        runtime
            .send(&event(
                10,
                &json!({"type":"message.user","text":"four","attachments":[]}),
            )?)
            .await?;
        f.until_sequence(&id, 10).await?;
        both_refused(f, &cookie, &id, &Seen::new(10), UNANSWERED).await?;
        for (seq, name) in [(11, "run.started"), (12, "run.completed")] {
            runtime
                .send(&event(seq, &json!({"type":name,"run_id":"r-10"}))?)
                .await?;
        }
        f.until_sequence(&id, 12).await?;
        let answer = leave_out(f, &cookie, &id, 10, &Seen::new(12)).await?;
        assert_eq!(
            (answer.0, &answer.1["left_out"]),
            (200, &json!([part(10, 12)]))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-578
/// Nothing runs, and yet a message waits: the person holds the Desktop's screen.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_578_refused_while_a_message_waits_for_the_hand_back(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        take_over::desktop(f, &task.id).await?;
        let mut runtime = f.runtime(&task).await?;
        turns(f, &mut runtime, &cookie, &task.id, &["one", "two"]).await?;
        // After a run the screen is given only once the runtime has said that its browser is ready.
        let ready = ServerFrame::ScreenReset {
            ok: true,
            ready: true,
            kept: true,
        };
        runtime.send(&ready).await?;
        runtime.roundtrip().await?;
        drop(runtime);
        let _held = take_over::take_over(f, &task.id, &cookie).await?;
        send(f, &cookie, &task.id, "three").await?;
        both_refused(f, &cookie, &task.id, &Seen::new(6), WAITS).await
    })
    .await
}

// TEST: GW-I-578
/// A run starts in the very moment of the choice, thirty times. Whichever is first: nothing is left out that the page
/// hadn't shown.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_578_a_run_that_starts_in_the_same_moment_is_never_left_out(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        let mut last = 9;
        for round in 0..30 {
            let seen = Seen::with(
                last,
                kept(f, &id)
                    .await?
                    .as_array()
                    .map_or(json!([]), |k| json!(k)),
            );
            let run = format!("r-{}", last + 1);
            let frames = [
                event(
                    last + 1,
                    &json!({"type":"message.user","text":"x","attachments":[]}),
                )?,
                event(last + 2, &json!({"type":"run.started","run_id":run}))?,
            ];
            let starts = async {
                for frame in &frames {
                    runtime.send(frame).await?;
                }
                Ok::<_, Box<dyn std::error::Error>>(())
            };
            let (answer, started) = tokio::join!(leave_out(f, &cookie, &id, 4, &seen), starts);
            started?;
            let answer = answer?;
            match refusal(&answer) {
                (200, _) => {
                    assert_eq!(
                        answer.1["left_out"],
                        json!([part(4, last)]),
                        "round {round}"
                    );
                }
                why => assert!(why == RUNS || why == NEW, "round {round}: {answer:?}"),
            }
            f.until_sequence(&id, last + 2).await?;
            runtime
                .send(&event(
                    last + 3,
                    &json!({"type":"run.completed","run_id":run}),
                )?)
                .await?;
            last += 3;
            f.until_sequence(&id, last).await?;
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-579
/// Both tabs have seen every event, but the second doesn't show the first one's choice yet: it would choose without
/// knowing.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_579_a_tab_that_does_not_show_the_other_ones_choice_is_refused(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, _runtime) = three_turns(f).await?;
        let first = leave_out(f, &cookie, &id, 7, &Seen::new(9)).await?;
        let now = json!([part(7, 9)]);
        assert_eq!((first.0, &first.1["left_out"]), (200, &now));
        let second = leave_out(f, &cookie, &id, 4, &Seen::new(9)).await?;
        assert_eq!(refusal(&second), NEW, "{second:?}");
        assert_eq!(kept(f, &id).await?, now);
        // Nor may it bring everything back: it doesn't know what that would be.
        let back = bring_back(f, &cookie, &id, None, &Seen::with(9, json!([part(4, 9)]))).await?;
        assert_eq!(refusal(&back), NEW, "{back:?}");
        assert_eq!(kept(f, &id).await?, now);
        // It shows the first one's fold now, and its person chooses again.
        let again = leave_out(f, &cookie, &id, 4, &Seen::with(9, now)).await?;
        assert_eq!((again.0, &again.1["left_out"]), (200, &json!([part(4, 9)])));
        Ok(())
    })
    .await
}

/// The task's status in the list and on its own read, which are one word.
async fn said(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<String> {
    let read = |path: String| async move {
        support::call(f, Method::GET, &path, cookie, (None, None)).await
    };
    let (_, own) = read(format!("/api/v1/conversations/{id}")).await?;
    let (_, list) = read("/api/v1/conversations".to_owned()).await?;
    let item = list["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == own["id"]))
        .ok_or("the task isn't listed")?;
    assert_eq!(item["run_status"], own["run_status"]);
    Ok(own["run_status"].as_str().ok_or("run_status")?.to_owned())
}

// TEST: GW-I-120
/// A run that is left out says nothing of the task any more: after going back before a refused message neither the list nor
/// the task's own read says that it failed.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_120_a_left_out_run_no_longer_gives_the_task_its_status(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        for (seq, what) in [
            (
                10,
                json!({"type":"message.user","text":"four","attachments":[]}),
            ),
            (11, json!({"type":"run.started","run_id":"r-10"})),
            (
                12,
                json!({"type":"run.failed","run_id":"r-10","code":"provider_error","reason":"http 400"}),
            ),
        ] {
            runtime.send(&event(seq, &what)?).await?;
        }
        f.until_sequence(&id, 12).await?;
        assert_eq!(said(f, &cookie, &id).await?, "failed");
        let out = leave_out(f, &cookie, &id, 10, &Seen::new(12)).await?;
        assert_eq!(out.0, 200, "{out:?}");
        assert_eq!(said(f, &cookie, &id).await?, "completed");
        let all = Seen::with(12, json!([part(10, 12)]));
        assert_eq!(leave_out(f, &cookie, &id, 1, &all).await?.0, 200);
        assert_eq!(said(f, &cookie, &id).await?, "idle", "nothing is in");
        let folded = Seen::with(12, json!([part(1, 12)]));
        assert_eq!(bring_back(f, &cookie, &id, None, &folded).await?.0, 200);
        assert_eq!(said(f, &cookie, &id).await?, "failed", "brought back");
        Ok(())
    })
    .await
}

// TEST: GW-I-580
/// The journal holds a choice that the task's record doesn't know (a restored backup, a damaged list): its runs fail with
/// `left_out_unreadable`, and the page offers to bring everything back. That has to reach the runtime with the next
/// message, though for the gateway nothing seems to change.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_580_everything_back_reaches_the_runtime_where_no_choice_was_kept(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        assert_eq!(kept(f, &id).await?, Value::Null);
        let back = bring_back(f, &cookie, &id, None, &Seen::new(9)).await?;
        assert_eq!((back.0, &back.1["left_out"]), (200, &json!([])));
        send(f, &cookie, &id, "four").await?;
        assert_eq!(
            given(f, &mut runtime, &id).await?,
            ("four".to_owned(), Some(json!([])))
        );
        Ok(())
    })
    .await
}

/// What is left out as the task's open page hears it next: the whole list.
async fn told(stream: &mut support::stream::Stream) -> Result<Value> {
    for _ in 0..64 {
        if let (None, ServerFrame::HistoryLeftOutChanged { left_out }) = stream.next().await? {
            return Ok(serde_json::to_value(left_out)?);
        }
    }
    Err("no history.left_out.changed".into())
}

// TEST: GW-I-579
/// Another tab hears of each change once, and of nothing that changed nothing: a refusal, or the same press again. The
/// next thing it hears after those is the next change.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_579_the_other_tab_is_told_of_each_change_once(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, _runtime) = three_turns(f).await?;
        let mut other = f.stream(&id, &cookie, 9).await?;
        let seen = Seen::new(9);
        let chosen = leave_out(f, &cookie, &id, 7, &seen).await?;
        assert_eq!(chosen.0, 200, "{chosen:?}");
        let now = json!([part(7, 9)]);
        assert_eq!(told(&mut other).await?, now);

        assert_eq!(leave_out(f, &cookie, &id, 7, &seen).await?, chosen);
        assert_eq!(refusal(&leave_out(f, &cookie, &id, 4, &seen).await?), NEW);
        let folded = Seen::with(9, now);
        assert_eq!(bring_back(f, &cookie, &id, None, &folded).await?.0, 200);
        assert_eq!(told(&mut other).await?, json!([]), "a change that was none");
        // It is no event of the task: a page that comes later reads the list with the task.
        let stored: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM events WHERE conversation_id=$1 AND frame::text LIKE '%left_out%'",
        )
        .bind(Uuid::parse_str(id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(stored, 0);
        Ok(())
    })
    .await
}

// TEST: GW-I-579
/// The answer was lost, and the person presses again from the same page: one change, the same answer, no error.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_579_the_same_press_twice_is_one_change(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, _runtime) = three_turns(f).await?;
        let seen = Seen::new(9);
        let first = leave_out(f, &cookie, &id, 4, &seen).await?;
        assert_eq!(first.0, 200, "{first:?}");
        assert_eq!(leave_out(f, &cookie, &id, 4, &seen).await?, first);
        // Bring back in both tabs at once: it is back once, and the later press isn't an error either.
        let folded = Seen::with(9, json!([part(4, 9)]));
        let (one, two) = tokio::join!(
            bring_back(f, &cookie, &id, None, &folded),
            bring_back(f, &cookie, &id, Some(4), &folded)
        );
        for answer in [one?, two?] {
            assert_eq!(
                (answer.0, &answer.1["left_out"]),
                (200, &json!([])),
                "{answer:?}"
            );
        }
        assert_eq!(
            kept(f, &id).await?,
            json!([]),
            "brought back, not never chosen"
        );
        Ok(())
    })
    .await
}

/// A lead whose `helper` was started after its first turn, and the lead's second turn after that.
async fn lead(f: &Fixture) -> Result<(String, ConversationId, ConversationId, Runtime)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&task).await?;
    turns(f, &mut runtime, &cookie, &task.id, &["one", "two"]).await?;
    // A moment passes on the database's clock between a turn and the helper's start, as in life.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let helper = f.conversation(owner.id).await?.id;
    let (team, channel) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO channels (id, owner_id, name, rule, kind) VALUES ($1, $2, 'Agent team', 'human', 'agent_team')")
        .bind(channel)
        .bind(owner.id)
        .execute(&f.pool)
        .await?;
    sqlx::query(
        "INSERT INTO agent_teams (id, channel_id, lead_conversation, owner_id, token_budget, deadline_at) \
         VALUES ($1, $2, $3, $4, 2000000, CURRENT_TIMESTAMP + INTERVAL '2 hours')",
    )
    .bind(team)
    .bind(channel)
    .bind(Uuid::parse_str(task.id.as_str())?)
    .bind(owner.id)
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "INSERT INTO agent_team_members (conversation_id, team_id, name, role, workspace, state) \
         VALUES ($1, $2, 'reader', 'reader', 'own_copy', 'working')",
    )
    .bind(Uuid::parse_str(helper.as_str())?)
    .bind(team)
    .execute(&f.pool)
    .await?;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    turns(f, &mut runtime, &cookie, &task.id, &["three"]).await?;
    Ok((cookie, task.id, helper, runtime))
}

// TEST: GW-I-583
/// Waits for the Product Owner's third answer. If going back stops the helpers instead, this turns round: accepted, every
/// helper ended, one that is just starting too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_583_no_point_before_a_leads_helpers_and_none_on_a_helper(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "[agent_teams]\nenabled = true\n", async |f| {
        let (cookie, id, helper, _runtime) = lead(f).await?;
        let before = leave_out(f, &cookie, &id, 4, &Seen::new(9)).await?;
        assert_eq!(refusal(&before), HELPERS, "{before:?}");
        assert_eq!(kept(f, &id).await?, Value::Null);
        let state: String =
            sqlx::query_scalar("SELECT state FROM agent_team_members WHERE conversation_id=$1")
                .bind(Uuid::parse_str(helper.as_str())?)
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(state, "working", "the helper goes on undisturbed");
        let after = leave_out(f, &cookie, &id, 7, &Seen::new(9)).await?;
        assert_eq!(after.0, 200, "a point after its helpers' start: {after:?}");

        let mut runtime = f.runtime_for(&helper).await?;
        for (seq, what) in [
            (
                1,
                json!({"type":"message.user","text":"read","attachments":[]}),
            ),
            (2, json!({"type":"run.started","run_id":"r-1"})),
            (3, json!({"type":"run.completed","run_id":"r-1"})),
        ] {
            runtime.send(&event(seq, &what)?).await?;
        }
        f.until_sequence(&helper, 3).await?;
        let own = leave_out(f, &cookie, &helper, 1, &Seen::new(3)).await?;
        assert_eq!(refusal(&own), (403, "team_helper"), "{own:?}");
        Ok(())
    })
    .await
}

// TEST: GW-I-583
/// The team has ended: none of its helpers works any more, so nothing keeps its person from leaving it out.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_583_a_team_that_has_ended_blocks_no_point(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "[agent_teams]\nenabled = true\n", async |f| {
        let (cookie, id, _, _runtime) = lead(f).await?;
        sqlx::query(
            "UPDATE agent_teams SET state='ended', ended_at=CURRENT_TIMESTAMP WHERE lead_conversation=$1",
        )
        .bind(Uuid::parse_str(id.as_str())?)
        .execute(&f.pool)
        .await?;
        let ended = leave_out(f, &cookie, &id, 4, &Seen::new(9)).await?;
        assert_eq!(
            (ended.0, &ended.1["left_out"]),
            (200, &json!([part(4, 9)])),
            "{ended:?}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-597
/// Somebody goes back and writes their message anew, again and again. Between a part and the next message stands only
/// the choice's own event, so it stays one part, however often.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_597_going_back_again_and_again_makes_one_part(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        let mut last = 9;
        let mut now = json!([]);
        for (round, text) in ["four", "five", "six"].into_iter().enumerate() {
            let from = last - 2;
            let chosen = leave_out(f, &cookie, &id, from, &Seen::with(last, now)).await?;
            now = json!([part(7, last)]);
            assert_eq!(
                (chosen.0, &chosen.1["left_out"]),
                (200, &now),
                "round {round}"
            );
            turns(f, &mut runtime, &cookie, &id, &[text]).await?;
            // The choice's event, the message, its run's start and end.
            last += 4;
            f.until_sequence(&id, last).await?;
        }
        // With a kept turn between there are two.
        turns(f, &mut runtime, &cookie, &id, &["seven"]).await?;
        last += 3;
        let apart = leave_out(f, &cookie, &id, last - 2, &Seen::with(last, now.clone())).await?;
        assert_eq!(
            (apart.0, &apart.1["left_out"]),
            (200, &json!([now[0], part(last - 2, last)]))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-597
/// 64 times a turn was left out and the next one kept. A 65th part of its own is refused; one that touches the last joins it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_597_the_65th_part_joins_or_is_refused(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        // 130 turns of three events: the second of every pair is left out, but for the last pair's.
        for turn in 0..130_u64 {
            let first = turn * 3 + 1;
            let run = format!("r-{first}");
            for (seq, what) in [
                (
                    first,
                    json!({"type":"message.user","text":"x","attachments":[]}),
                ),
                (first + 1, json!({"type":"run.started","run_id":run})),
                (first + 2, json!({"type":"run.completed","run_id":run})),
            ] {
                f.gateway
                    .events()
                    .append(&task.id, event(seq, &what)?)
                    .await?;
            }
        }
        let parts: Vec<Value> = (0..64_u64)
            .map(|pair| part(pair * 6 + 4, pair * 6 + 6))
            .collect();
        sqlx::query("UPDATE conversations SET left_out=$2 WHERE id=$1")
            .bind(Uuid::parse_str(task.id.as_str())?)
            .bind(json!(parts))
            .execute(&f.pool)
            .await?;
        let seen = Seen::with(390, json!(parts));
        // The last turn, with a kept one before it: a part of its own.
        let alone = leave_out(f, &cookie, &task.id, 388, &seen).await?;
        assert_eq!(refusal(&alone), TOO_MANY, "{alone:?}");
        assert_eq!(kept(f, &task.id).await?, json!(parts));
        // From the kept turn on, right behind the 64th part: nothing lies between them, so they are one.
        let joined = leave_out(f, &cookie, &task.id, 385, &seen).await?;
        let mut expected = parts;
        expected[63] = part(382, 390);
        assert_eq!((joined.0, &joined.1["left_out"]), (200, &json!(expected)));
        Ok(())
    })
    .await
}
