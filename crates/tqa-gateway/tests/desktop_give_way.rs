//! GW-I-305 (ADR-0039 section 10, amended 17 Oct 2026; real-world use before 17.0: desktop tasks waited 3 min 20 s and
//! 9.5 min for desktops whose tasks had finished): with `desktop.max_sessions` reached, an idle desktop gives way to a
//! waiting desktop task, but only while its browser's profile is known empty (a clean run-end reset, no Take over
//! since), and never while a run is active or it is pinned. A desktop whose reset this gateway hasn't seen keeps its
//! place (GW-I-224). GW-I-308: the same guard holds when a non-desktop task waits for a slot. GW-I-398: the guard is for
//! giving way unasked; an administrator's Stop takes an idle desktop that may hold a sign-in, and is refused only while
//! a person holds its screen. GW-I-499: nor does a Desktop taken over hand its workspace's lease to another task of
//! that workspace; deleting the workspace, its owner's own act, still retires it.
#[path = "support/fixture.rs"]
mod support;

use std::sync::atomic::Ordering;

use futures::SinkExt;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{DEADLINE, Fixture, TestResult};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use tqa_types::{ConversationId, Event, ServerFrame};
use uuid::Uuid;

const CONFIG: &str = "[admission]\nslots=4\nper_user=4\n[desktop]\nmax_sessions=1";

/// A Desktop template, and `conversation` bound to it.
async fn desktop(f: &Fixture, conversation: &ConversationId) -> TestResult {
    sqlx::query("INSERT INTO templates (name,display_name,image,capabilities,is_default,version,last_set_by) VALUES ('desktop','Desktop',$1,'{shell,browser,desktop}',false,1,'admin') ON CONFLICT (name) DO NOTHING")
        .bind(format!("sha256:{}", "4".repeat(64)))
        .execute(&f.pool)
        .await?;
    sqlx::query("UPDATE conversations SET template='desktop' WHERE id=$1")
        .bind(Uuid::parse_str(conversation.as_str())?)
        .execute(&f.pool)
        .await?;
    Ok(())
}

/// One run event at `seq`, waited for: frames on the link are handled in order, so what was sent before it is too.
async fn event(
    f: &Fixture,
    runtime: &mut support::runtime::Runtime,
    id: &ConversationId,
    (seq, run): (u64, &str),
    event: Event,
) -> TestResult {
    runtime
        .send(&ServerFrame::Event {
            seq: seq.into(),
            run_id: Some(run.parse()?),
            step: None,
            ts: "2026-10-17T12:00:00Z".into(),
            event,
        })
        .await?;
    f.until_sequence(id, seq).await
}

/// Run `run` starts and completes at `seq` and `seq + 1`, and the runtime's reset after it reports `ok`.
async fn ran_and_reset(
    f: &Fixture,
    runtime: &mut support::runtime::Runtime,
    id: &ConversationId,
    (seq, run): (u64, &str),
    ok: bool,
) -> TestResult {
    let run_id: tqa_types::RunId = run.parse()?;
    event(
        f,
        runtime,
        id,
        (seq, run),
        Event::RunStarted {
            run_id: run_id.clone(),
        },
    )
    .await?;
    event(
        f,
        runtime,
        id,
        (seq + 1, run),
        Event::RunCompleted { run_id },
    )
    .await?;
    runtime
        .send(&ServerFrame::ScreenReset {
            ok,
            ready: true,
            kept: false,
        })
        .await?;
    Ok(())
}

/// A desktop task with its sandbox live (`first`), and a second desktop task with a message waiting for a desktop.
async fn two_desktops(
    f: &Fixture,
) -> Result<
    (
        ConversationId,
        support::runtime::Runtime,
        ConversationId,
        String,
    ),
    Box<dyn std::error::Error>,
> {
    let (user, cookie) = f.admin().await?;
    let first = f.conversation(user.id).await?;
    desktop(f, &first.id).await?;
    let runtime = f.runtime(&first).await?;
    let second = f.conversation(user.id).await?;
    desktop(f, &second.id).await?;
    Ok((first.id, runtime, second.id, cookie))
}

async fn message(f: &Fixture, id: &ConversationId, cookie: &str, key: &str) -> TestResult {
    let accepted = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(key),
            &json!({"text": "work"}),
        )
        .await?;
    assert_eq!(accepted.status(), 202);
    Ok(())
}

/// Pins or unpins `conversation`, as its person does.
async fn pin(f: &Fixture, conversation: &ConversationId, pinned: bool) -> TestResult {
    sqlx::query("UPDATE conversations SET pinned=$2 WHERE id=$1")
        .bind(Uuid::parse_str(conversation.as_str())?)
        .bind(pinned)
        .execute(&f.pool)
        .await?;
    Ok(())
}

/// Admission passes until `second` has a sandbox: the idle desktop gave way.
async fn gives_way(f: &Fixture, second: &ConversationId) -> TestResult {
    tokio::time::timeout(DEADLINE * 4, async {
        while f.backend.created(second).is_none() {
            f.gateway.sandboxes().admission_pass_now().await?;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })
    .await??;
    assert!(
        f.backend.destroys.load(Ordering::SeqCst) >= 1,
        "the idle desktop was retired for it"
    );
    Ok(())
}

/// Several admission passes, and the first desktop is still there: the second waits.
async fn keeps_its_place(f: &Fixture, second: &ConversationId, why: &str) -> TestResult {
    for _ in 0..5 {
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0, "{why}");
    assert!(f.backend.created(second).is_none(), "{why}");
    Ok(())
}

// TEST: GW-I-305
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_305_a_finished_desktop_gives_way_to_a_waiting_one(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (first, mut runtime, second, cookie) = two_desktops(f).await?;
        ran_and_reset(f, &mut runtime, &first, (1, "r-1"), true).await?;
        message(f, &second, &cookie, "second").await?;
        gives_way(f, &second).await
    })
    .await
}

// TEST: GW-I-412
/// Since 18.4.0 a run's end keeps the browser (ADR-0039 section 6, amended 10 Dec 2026): a finished desktop whose
/// reset said `kept` is released all the same, and gives way to a waiting one with what the agent left in it; a task
/// that keeps its sign-in never does (admission leaves it out), until the switch is off.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_412_a_desktop_whose_run_end_kept_the_browser_gives_way_unless_it_keeps_its_sign_in(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (first, mut runtime, second, cookie) = two_desktops(f).await?;
        sqlx::query("UPDATE conversations SET keep_sign_in=true WHERE id=$1")
            .bind(Uuid::parse_str(first.as_str())?)
            .execute(&f.pool)
            .await?;
        let run_id: tqa_types::RunId = "r-1".parse()?;
        let started = Event::RunStarted {
            run_id: run_id.clone(),
        };
        event(f, &mut runtime, &first, (1, "r-1"), started).await?;
        event(
            f,
            &mut runtime,
            &first,
            (2, "r-1"),
            Event::RunCompleted { run_id },
        )
        .await?;
        runtime
            .send(&ServerFrame::ScreenReset {
                ok: true,
                ready: true,
                kept: true,
            })
            .await?;
        message(f, &second, &cookie, "second").await?;
        keeps_its_place(f, &second, "its task keeps its sign-in").await?;
        sqlx::query("UPDATE conversations SET keep_sign_in=false WHERE id=$1")
            .bind(Uuid::parse_str(first.as_str())?)
            .execute(&f.pool)
            .await?;
        gives_way(f, &second).await
    })
    .await
}

// TEST: GW-I-305
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_305_a_desktop_taken_over_since_its_reset_keeps_its_sign_in(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (first, mut runtime, second, cookie) = two_desktops(f).await?;
        ran_and_reset(f, &mut runtime, &first, (1, "r-1"), true).await?;
        // The person takes over (granted after the reset) and hands back without a run: a sign-in may be there.
        let mut page = viewer(f, &first, &cookie).await?;
        let _bridge = bridge(f, &first).await?;
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_holder(&mut page, "you").await?;
        drop(page);
        message(f, &second, &cookie, "second").await?;
        keeps_its_place(
            f,
            &second,
            "a Take over since the reset: its sign-in serves the next run",
        )
        .await?;
        // That run's end empties the profile: then it gives way.
        ran_and_reset(f, &mut runtime, &first, (3, "r-2"), true).await?;
        gives_way(f, &second).await
    })
    .await
}

// TEST: GW-I-305
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_305_a_running_or_pinned_desktop_or_a_failed_reset_keeps_its_place(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (first, mut runtime, second, cookie) = two_desktops(f).await?;
        // A reset that couldn't empty the profile.
        ran_and_reset(f, &mut runtime, &first, (1, "r-1"), false).await?;
        message(f, &second, &cookie, "second").await?;
        keeps_its_place(f, &second, "a failed reset leaves the profile unknown").await?;
        // From a clean reset on, the profile is known empty until a Take over, and a run doesn't change that: whenever
        // no run is active, the gateway's own admission pass (every second) may retire the desktop. So it is pinned
        // whenever it is idle until the end. Loaded CI runners hit both moments it wasn't (from 14 Nov 2026).
        pin(f, &first, true).await?;
        // A clean reset, then a run that hasn't ended: unpinned only while that run is active.
        ran_and_reset(f, &mut runtime, &first, (3, "r-2"), true).await?;
        event(
            f,
            &mut runtime,
            &first,
            (5, "r-3"),
            Event::RunStarted {
                run_id: "r-3".parse()?,
            },
        )
        .await?;
        pin(f, &first, false).await?;
        keeps_its_place(f, &second, "a run is active").await?;
        // Pinned by its person before that run ends, then a clean reset: it keeps its place.
        pin(f, &first, true).await?;
        event(
            f,
            &mut runtime,
            &first,
            (6, "r-3"),
            Event::RunCompleted {
                run_id: "r-3".parse()?,
            },
        )
        .await?;
        runtime
            .send(&ServerFrame::ScreenReset {
                ok: true,
                ready: true,
                kept: false,
            })
            .await?;
        keeps_its_place(f, &second, "pinned").await?;
        pin(f, &first, false).await?;
        gives_way(f, &second).await
    })
    .await
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The task's screen, opened as its page does.
async fn viewer(
    f: &Fixture,
    id: &ConversationId,
    cookie: &str,
) -> Result<Socket, Box<dyn std::error::Error>> {
    let mut request = f
        .url(&format!("/api/v1/conversations/{id}/screen"))
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert("cookie", cookie.parse()?);
    request.headers_mut().insert("origin", f.origin().parse()?);
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}

/// The runtime's bridge dial for the task's screen.
async fn bridge(f: &Fixture, id: &ConversationId) -> Result<Socket, Box<dyn std::error::Error>> {
    use secrecy::ExposeSecret;
    let token = f.backend.token(id).ok_or("a runtime token")?;
    let mut request = f
        .url("/runtime/screen")
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {}", token.expose_secret()).parse()?,
    );
    Ok(
        tokio::time::timeout(DEADLINE * 4, tokio_tungstenite::connect_async(request))
            .await??
            .0,
    )
}

/// Reads control frames until one names `holder`.
async fn until_holder(page: &mut Socket, holder: &str) -> TestResult {
    use futures::StreamExt;
    tokio::time::timeout(DEADLINE * 4, async {
        while let Some(message) = page.next().await {
            if names_holder(&message?, holder)? {
                return Ok(());
            }
        }
        Err::<(), Box<dyn std::error::Error>>("the screen closed".into())
    })
    .await?
}

/// Whether `message` is a control frame naming `holder`.
fn names_holder(message: &Message, holder: &str) -> Result<bool, Box<dyn std::error::Error>> {
    let Message::Text(text) = message else {
        return Ok(false);
    };
    let value: serde_json::Value = serde_json::from_str(text)?;
    Ok(value["type"] == "control" && value["holder"] == holder)
}

// TEST: GW-I-308
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_308_a_desktop_that_may_hold_a_sign_in_isnt_evicted_for_a_slot(
    pool: PgPool,
) -> TestResult {
    // Found on 17 Oct 2026: a slot's eviction took any idle sandbox, a Desktop with a hand sign-in too. One slot, an
    // idle Desktop in it, and a task on another environment waiting for the slot.
    support::run_configured(
        pool,
        None,
        "[admission]\nslots=1\nper_user=1\n[desktop]\nmax_sessions=1",
        async |f| {
            let (user, cookie) = f.admin().await?;
            let first = f.conversation(user.id).await?;
            desktop(f, &first.id).await?;
            let mut runtime = f.runtime(&first).await?;
            ran_and_reset(f, &mut runtime, &first.id, (1, "r-1"), true).await?;
            let mut page = viewer(f, &first.id, &cookie).await?;
            let _bridge = bridge(f, &first.id).await?;
            page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
                .await?;
            until_holder(&mut page, "you").await?;
            drop(page);
            // Another person's task, so it waits for the slot, not for its owner's cap.
            let (other, other_cookie) = f.member("slot-waiter@example.invalid").await?;
            let plain = f.conversation(other.id).await?;
            message(f, &plain.id, &other_cookie, "plain").await?;
            keeps_its_place(
                f,
                &plain.id,
                "a Take over since the reset: not evicted for a slot",
            )
            .await?;
            // The next run's end empties the profile: then the slot's eviction may take it.
            ran_and_reset(f, &mut runtime, &first.id, (3, "r-2"), true).await?;
            gives_way(f, &plain.id).await
        },
    )
    .await
}

/// Whether the Sandboxes listing lets an administrator stop `id`'s sandbox, and the reason it gives when not.
async fn stoppable(
    f: &Fixture,
    cookie: &str,
    id: &str,
) -> Result<(bool, Value, bool), Box<dyn std::error::Error>> {
    let (status, body) = support::call(
        f,
        Method::GET,
        "/api/v1/admin/sandboxes",
        cookie,
        (None, None),
    )
    .await?;
    assert_eq!(status, 200, "{body}");
    let row = body["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .find(|row| row["conversation_id"] == id)
        .ok_or("the desktop isn't listed")?;
    Ok((
        row["can_stop"].as_bool().ok_or("can_stop")?,
        row["stop_refusal"].clone(),
        // 18.2.2 (GW-I-399): whether a person holds its screen now, so the page can say so, not "It is working now".
        row["screen_held"].as_bool().ok_or("screen_held")?,
    ))
}

// TEST: GW-I-398
// TEST: GW-I-399
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_398_an_administrators_stop_takes_an_idle_desktop_that_may_hold_a_sign_in(
    pool: PgPool,
) -> TestResult {
    // Found by the Product Owner on 18.2.0 (23 Nov 2026): a Desktop task that kept its sign-in, idle for two hours
    // after a Take over was handed back, had Stop now dimmed as "It is working now". The stop used eviction's guard
    // (the profile known empty), which a kept sign-in, a Take over since the last reset, a new sandbox and a gateway
    // restart all fail; kept on, such a desktop doesn't idle out either, so it held its place until its lifetime's
    // end unless the keep was switched off or the task deleted. The Sandboxes page's decision 5: a Desktop with a
    // kept sign-in can be stopped; a held screen is refused.
    support::run_configured(pool, None, CONFIG, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        desktop(f, &task.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let id = task.id.to_string();
        let stop = format!("/api/v1/admin/sandboxes/{id}/stop");
        // A new sandbox, no reset seen (as every desktop is after a gateway restart): it gives way to nobody, and a
        // person may stop it.
        assert_eq!(
            stoppable(f, &cookie, &id).await?,
            (true, Value::Null, false)
        );
        // Its run ends with the sign-in kept, and the person takes over: while they hold the screen, a stop is refused.
        let run: tqa_types::RunId = "r-1".parse()?;
        let started = Event::RunStarted {
            run_id: run.clone(),
        };
        event(f, &mut runtime, &task.id, (1, "r-1"), started).await?;
        let completed = Event::RunCompleted { run_id: run };
        event(f, &mut runtime, &task.id, (2, "r-1"), completed).await?;
        runtime
            .send(&ServerFrame::ScreenReset {
                ok: true,
                ready: true,
                kept: true,
            })
            .await?;
        let mut page = viewer(f, &task.id, &cookie).await?;
        let _bridge = bridge(f, &task.id).await?;
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_holder(&mut page, "you").await?;
        assert_eq!(
            stoppable(f, &cookie, &id).await?,
            (false, json!("working"), true)
        );
        let (status, body) =
            support::call(f, Method::POST, &stop, &cookie, (None, Some("held"))).await?;
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (409, Some("working")),
            "{body}"
        );
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        // Handed back, the sign-in still in it and never known empty: it is the person's to stop.
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        assert_eq!(
            stoppable(f, &cookie, &id).await?,
            (true, Value::Null, false)
        );
        let (status, body) =
            support::call(f, Method::POST, &stop, &cookie, (None, Some("handed-back"))).await?;
        assert_eq!((status, &body), (202, &json!({"stopping": true})));
        f.until_released(&task.id).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

/// Two passes of the task's worker see the clock as it stands, and the half second after them brings no teardown: a
/// retirement begun runs in the background. A retired sandbox's worker reads the clock no more, so the teardown is
/// asked about before the wait for those passes can fail.
async fn not_retired(f: &Fixture, why: &str) -> TestResult {
    let passes = async {
        f.clock.observed().await?;
        f.clock.observed().await
    }
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0, "{why}");
    passes
}

// TEST: GW-I-498
/// A Desktop taken over is never retired as idle under the person (found by the Product Owner on 18 Dec 2026: taken
/// over 7 minutes after its run ended, it was retired as idle 7 minutes later). Once handed back, idle time counts from
/// the hand-back, not from the run's end, so the person doesn't lose it the moment they hand it back.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_498_a_desktop_taken_over_is_not_retired_as_idle_until_handed_back_and_idle(
    pool: PgPool,
) -> TestResult {
    use std::time::Duration;
    support::run(pool, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        desktop(f, &task.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        let run: tqa_types::RunId = "r-1".parse()?;
        let started = Event::RunStarted {
            run_id: run.clone(),
        };
        event(f, &mut runtime, &task.id, (1, "r-1"), started).await?;
        let completed = Event::RunCompleted { run_id: run };
        event(f, &mut runtime, &task.id, (2, "r-1"), completed).await?;
        runtime
            .send(&ServerFrame::ScreenReset {
                ok: true,
                ready: true,
                kept: false,
            })
            .await?;
        let mut page = viewer(f, &task.id, &cookie).await?;
        let _bridge = bridge(f, &task.id).await?;
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_holder(&mut page, "you").await?;
        not_retired(f, "taken over, within the idle window").await?;
        // Twice the 600 s idle window since the run's end, the person still holding the screen.
        f.clock.advance(Duration::from_mins(20));
        not_retired(f, "a Desktop taken over is not idle").await?;
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        not_retired(f, "just handed back").await?;
        f.clock.advance(Duration::from_secs(599));
        not_retired(
            f,
            "idle time counts from the hand-back, not from the run's end",
        )
        .await?;
        f.clock.advance(Duration::from_secs(1));
        f.until_released(&task.id).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-498
/// Nor is a Desktop taken over retired at its lifetime (ADR-0039 section 6, amended 18 Dec 2026: no rule of the
/// gateway's own ends a Take over), idle or busy, past the grace as well. Once handed back, the lifetime applies again:
/// the next check retires it, busy, as before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_498_a_desktop_taken_over_is_not_retired_at_its_lifetime_until_handed_back(
    pool: PgPool,
) -> TestResult {
    use std::time::Duration;
    // A one-minute lifetime and a one-day idle window, so only the lifetime acts (as GW-I-066's tests do).
    const LIFETIME: &str = "[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
    support::run_configured(pool, None, LIFETIME, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        desktop(f, &task.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        let run: tqa_types::RunId = "r-1".parse()?;
        let started = Event::RunStarted {
            run_id: run.clone(),
        };
        event(f, &mut runtime, &task.id, (1, "r-1"), started).await?;
        let completed = Event::RunCompleted { run_id: run };
        event(f, &mut runtime, &task.id, (2, "r-1"), completed).await?;
        runtime
            .send(&ServerFrame::ScreenReset {
                ok: true,
                ready: true,
                kept: false,
            })
            .await?;
        let mut page = viewer(f, &task.id, &cookie).await?;
        let _bridge = bridge(f, &task.id).await?;
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_holder(&mut page, "you").await?;
        not_retired(f, "taken over, within the lifetime").await?;
        f.clock.advance(Duration::from_secs(61));
        not_retired(f, "taken over, idle past its lifetime").await?;
        // A run active meanwhile (a resumed one, say): past the lifetime and its two-minute grace, still held.
        let resumed = Event::RunStarted {
            run_id: "r-2".parse()?,
        };
        event(f, &mut runtime, &task.id, (3, "r-2"), resumed).await?;
        f.clock.advance(Duration::from_secs(121));
        not_retired(f, "taken over, busy past its lifetime and grace").await?;
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        // Busy past the grace, the next check retires it busy and starts its replacement (GW-I-066).
        tokio::time::timeout(DEADLINE, async {
            while f.backend.destroys.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-498
/// A message that waited through a Take over reaches the agent when the Desktop is handed back past its lifetime: the
/// sandbox is retired, its replacement starts, and the message goes to it once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_498_a_message_held_by_a_take_over_goes_on_when_handed_back_past_the_lifetime(
    pool: PgPool,
) -> TestResult {
    use std::time::Duration;
    const LIFETIME: &str = "[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
    support::run_configured(pool, None, LIFETIME, async |f| {
        let (user, cookie) = f.admin().await?;
        let task = f.conversation(user.id).await?;
        desktop(f, &task.id).await?;
        f.clock.freeze();
        let mut runtime = f.runtime(&task).await?;
        ran_and_reset(f, &mut runtime, &task.id, (1, "r-1"), true).await?;
        let (mut page, _bridge) = taken_over(f, &task.id, &cookie).await?;
        message(f, &task.id, &cookie, "while-held").await?;
        not_retired(f, "taken over, within the lifetime").await?;
        f.clock.advance(Duration::from_secs(61));
        not_retired(f, "taken over, past its lifetime").await?;
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        tokio::time::timeout(DEADLINE * 4, async {
            while f.backend.destroys.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(
            |_| "handed back past its lifetime, the Desktop is never retired and the message waits",
        )?;
        // The gateway starts the replacement by itself: nothing here asks for one.
        tokio::time::timeout(DEADLINE * 4, async {
            while f.backend.creates.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| "no replacement starts for the message that waits")?;
        let mut replacement = f.runtime_of_sandbox(&task.id).await?;
        assert!(matches!(
            replacement.action().await?,
            tqa_types::ClientFrame::UserMessage { .. }
        ));
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        assert_eq!(f.backend.creates.load(Ordering::SeqCst), 2);
        Ok(())
    })
    .await
}

/// A Desktop task and a second task on one workspace, made as the person does; the Desktop's sandbox holds the
/// workspace, its run ended and its reset seen. Returns the workspace too.
async fn desktop_holds_a_workspace(
    f: &Fixture,
) -> Result<
    (
        String,
        ConversationId,
        support::runtime::Runtime,
        ConversationId,
        String,
    ),
    Box<dyn std::error::Error>,
> {
    let (_, cookie) = f.admin().await?;
    let (status, created) = support::call(
        f,
        Method::POST,
        "/api/v1/workspaces",
        &cookie,
        (Some(json!({"name": "Shared"})), None),
    )
    .await?;
    assert_eq!(status, 201, "{created}");
    let workspace = created["id"].as_str().ok_or("workspace id")?.to_owned();
    let mut tasks = Vec::new();
    for key in ["desktop-task", "other-task"] {
        let (status, task) = support::call(
            f,
            Method::POST,
            "/api/v1/conversations",
            &cookie,
            (
                Some(json!({"title": "Task", "model_route": "local", "workspace_id": workspace})),
                Some(key),
            ),
        )
        .await?;
        assert_eq!(status, 201, "{task}");
        tasks.push(
            task["id"]
                .as_str()
                .ok_or("task id")?
                .parse::<ConversationId>()?,
        );
    }
    let second = tasks.pop().ok_or("second")?;
    let first = tasks.pop().ok_or("first")?;
    desktop(f, &first).await?;
    let mut runtime = f.runtime_for(&first).await?;
    ran_and_reset(f, &mut runtime, &first, (1, "r-1"), true).await?;
    Ok((workspace, first, runtime, second, cookie))
}

/// The person takes over `id`'s screen: the page that holds it, and the runtime's bridge, kept open by the caller.
async fn taken_over(
    f: &Fixture,
    id: &ConversationId,
    cookie: &str,
) -> Result<(Socket, Socket), Box<dyn std::error::Error>> {
    let mut page = viewer(f, id, cookie).await?;
    let bridge = bridge(f, id).await?;
    page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
        .await?;
    until_holder(&mut page, "you").await?;
    Ok((page, bridge))
}

// TEST: GW-I-499
/// A Desktop taken over never hands its workspace's lease to another task of that workspace (ADR-0039 section 6,
/// amended 19 Dec 2026: the hand-over never asked whether the screen was held, so a message to the other task retired
/// the Desktop under the person). The other task waits for the workspace; once handed back, the next admission pass
/// hands the workspace over, as before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_499_a_desktop_taken_over_keeps_its_workspace_until_handed_back(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, first, _runtime, second, cookie) = desktop_holds_a_workspace(f).await?;
        let (mut page, _bridge) = taken_over(f, &first, &cookie).await?;
        message(f, &second, &cookie, "second").await?;
        keeps_its_place(
            f,
            &second,
            "a Desktop taken over never hands its workspace over",
        )
        .await?;
        let waiting = f.stream(&second, &cookie, 0).await?;
        assert_eq!(
            (waiting.initial, waiting.initial_reason),
            (
                tqa_types::SandboxState::Queued,
                Some(tqa_types::QueueReason::Workspace)
            ),
            "the other task's page says it waits for the workspace"
        );
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        gives_way(f, &second).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

/// `workspace`'s lease ends `seconds` from now. Only a run sends heartbeats, so it ends 90 s after the holder's run did.
async fn lease_ends_in(f: &Fixture, workspace: &str, seconds: f64) -> TestResult {
    sqlx::query(
        "UPDATE workspaces SET lease_expires_at=CURRENT_TIMESTAMP+make_interval(secs=>$2) WHERE id=$1",
    )
    .bind(Uuid::parse_str(workspace)?)
    .bind(seconds)
    .execute(&f.pool)
    .await?;
    Ok(())
}

/// The seconds `workspace`'s lease still has.
async fn lease_left(f: &Fixture, workspace: &str) -> Result<f64, Box<dyn std::error::Error>> {
    Ok(sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM lease_expires_at-CURRENT_TIMESTAMP)::float8 FROM workspaces WHERE id=$1",
    )
    .bind(Uuid::parse_str(workspace)?)
    .fetch_one(&f.pool)
    .await?)
}

/// Waits until the gateway renewed `workspace`'s lease (90 s by default), well before the next renewal is due (30 s).
async fn renewed(f: &Fixture, workspace: &str, why: &'static str) -> TestResult {
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while lease_left(f, workspace).await? < 60.0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| why)?
}

// TEST: GW-I-499
/// Nor once its lease has run out, which is the ordinary case: a Take over outlasts the 90 s after the run's end, and a
/// Desktop with no run sends no heartbeats. The person holds its screen, so it isn't dead; handed back, it gives way.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_499_a_desktop_taken_over_keeps_its_workspace_after_its_lease_ran_out(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (workspace, first, _runtime, second, cookie) = desktop_holds_a_workspace(f).await?;
        lease_ends_in(f, &workspace, 5.0).await?;
        let (mut page, _bridge) = taken_over(f, &first, &cookie).await?;
        // After the renewal at the hold's start the next is 30 s away: the lease stays run out meanwhile.
        renewed(f, &workspace, "no renewal at the Take over").await?;
        lease_ends_in(f, &workspace, -1.0).await?;
        message(f, &second, &cookie, "second").await?;
        keeps_its_place(f, &second, "taken over, its lease run out").await?;
        assert!(lease_left(f, &workspace).await? < 0.0, "it was run out");
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        gives_way(f, &second).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-499
/// What the person wrote to the Desktop's own task during a long Take over goes first at the hand-back, before the other
/// task that waits: the lease is kept while they hold the screen, so the task isn't taken for dead with its turn.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_499_a_message_held_through_a_long_take_over_goes_before_the_task_that_waits(
    pool: PgPool,
) -> TestResult {
    const LEASE: &str = "[workspaces]\nlease_ttl_seconds=10";
    support::run_configured(pool, None, LEASE, async |f| {
        let (workspace, first, mut runtime, second, cookie) = desktop_holds_a_workspace(f).await?;
        // As the run's last heartbeat leaves it: a new sandbox's first lease is longer, for its start.
        lease_ends_in(f, &workspace, 10.0).await?;
        let (mut page, _bridge) = taken_over(f, &first, &cookie).await?;
        message(f, &first, &cookie, "its-own").await?;
        // Past that lease by the clock: only the gateway can have renewed it.
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        let left = lease_left(f, &workspace).await?;
        assert!(left > 5.0, "renewed a third of it apart, not once: {left}");
        message(f, &second, &cookie, "second").await?;
        keeps_its_place(f, &second, "taken over for longer than the lease").await?;
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        keeps_its_place(f, &second, "its own message goes first").await?;
        assert!(matches!(
            runtime.action().await?,
            tqa_types::ClientFrame::UserMessage { .. }
        ));
        ran_and_reset(f, &mut runtime, &first, (3, "r-2"), true).await?;
        gives_way(f, &second).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-499
/// The renewals only ever extend the lease: a new sandbox's first one is longer, and cut back it could lapse under the
/// next run. One that fails is tried again at once, and the hand-back leaves a fresh lease for the next run.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_499_a_take_over_never_shortens_the_lease_and_leaves_it_fresh(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (workspace, first, _runtime, _second, cookie) = desktop_holds_a_workspace(f).await?;
        lease_ends_in(f, &workspace, 600.0).await?;
        let (mut page, _bridge) = taken_over(f, &first, &cookie).await?;
        not_retired(f, "taken over").await?;
        let left = lease_left(f, &workspace).await?;
        assert!(left > 500.0, "the Take over cut the lease back: {left}");
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        not_retired(f, "handed back").await?;
        lease_ends_in(f, &workspace, 20.0).await?;
        // The database refuses the renewal at the Take over (a write that waits for a row lock would go through later).
        sqlx::raw_sql(
            "CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'refused'; END $$; \
             CREATE TRIGGER refuse BEFORE UPDATE OF lease_expires_at ON workspaces EXECUTE FUNCTION refuse()",
        )
        .execute(&f.pool)
        .await?;
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_holder(&mut page, "you").await?;
        not_retired(f, "taken over, its renewal refused").await?;
        assert!(lease_left(f, &workspace).await? < 20.0, "it was refused");
        sqlx::raw_sql("DROP TRIGGER refuse ON workspaces")
            .execute(&f.pool)
            .await?;
        renewed(f, &workspace, "a failed renewal isn't tried again").await?;
        lease_ends_in(f, &workspace, 5.0).await?;
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        renewed(f, &workspace, "the hand-back leaves an old lease").await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        Ok(())
    })
    .await
}

// TEST: GW-I-499
/// The control: the same Desktop, not taken over, hands its workspace over at once, as before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_499_a_desktop_not_taken_over_hands_its_workspace_over_at_once(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (_, _first, _runtime, second, cookie) = desktop_holds_a_workspace(f).await?;
        message(f, &second, &cookie, "second").await?;
        gives_way(f, &second).await
    })
    .await
}

// TEST: GW-I-499
/// Deleting the workspace is its owner's own act: a Desktop on it whose screen they hold is retired with it, as
/// before (workspace Delete keeps its answer; only the hand-over to another task asks about the screen).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_499_deleting_the_workspace_still_retires_a_desktop_taken_over(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (workspace, first, _runtime, _second, cookie) = desktop_holds_a_workspace(f).await?;
        let (_page, _bridge) = taken_over(f, &first, &cookie).await?;
        let (status, body) = support::call(
            f,
            Method::DELETE,
            &format!("/api/v1/workspaces/{workspace}?with_conversations=true"),
            &cookie,
            (None, None),
        )
        .await?;
        assert_eq!(status, 204, "{body}");
        f.until_released(&first).await?;
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-524
/// A restart of the gateway ends a Take over, as its page's connection ends with it; it never ends the Desktop under the
/// person (no rule of the gateway's own does: the Product Owner, 18 Dec 2026). One held past its lifetime counts its
/// lifetime from that start, so the person takes it over again; one handed back before the stop goes at the start.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_524_a_desktop_held_past_its_lifetime_outlives_a_restart(pool: PgPool) -> TestResult {
    use std::time::Duration;
    const TWO: &str = "[admission]\nslots=4\nper_user=4\n[desktop]\nmax_sessions=2\n[sandbox]\nmax_lifetime_seconds=60\nidle_seconds=86400";
    Box::pin(support::run_restarting_with(pool, None, TWO, async |f| {
        let (user, cookie) = f.admin().await?;
        let (held, back) = (
            f.conversation(user.id).await?,
            f.conversation(user.id).await?,
        );
        f.clock.freeze();
        let mut links = Vec::new();
        for task in [&held, &back] {
            desktop(f, &task.id).await?;
            links.push(f.runtime(task).await?);
        }
        let (first, second) = (
            taken_over(f, &held.id, &cookie).await?,
            taken_over(f, &back.id, &cookie).await?,
        );
        let (mut page, _bridge) = second;
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        // Both notices are stored before the stop, which would end a write still going.
        tokio::time::timeout(DEADLINE, async {
            while sqlx::query_scalar::<_, i64>("SELECT count(*) FROM screen_notices")
                .fetch_one(&f.pool)
                .await?
                < 3
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            Ok::<(), sqlx::Error>(())
        })
        .await??;
        sqlx::query(
            "UPDATE sandbox_instances SET started_at = CURRENT_TIMESTAMP - interval '2 hours'",
        )
        .execute(&f.pool)
        .await?;
        drop((first, page, links));
        let before = f.backend.destroys.load(Ordering::SeqCst);
        f.restart_keeping_clock().await?;
        let _links = (f.runtime(&held).await?, f.runtime(&back).await);
        tokio::time::timeout(DEADLINE, async {
            while f.backend.destroys.load(Ordering::SeqCst) == before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| "the one handed back didn't go at the start")?;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let left = f.backend.list_conversations().await?;
        assert!(
            left.contains(&held.id),
            "the Desktop held at the stop was removed"
        );
        assert!(!left.contains(&back.id), "the one handed back stayed");
        // The person takes it over again and holds it past the whole lifetime; handed back, it goes as any other.
        let (mut page, _bridge) = taken_over(f, &held.id, &cookie).await?;
        f.clock.advance(Duration::from_secs(61));
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(
            f.backend.list_conversations().await?.contains(&held.id),
            "held again"
        );
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        tokio::time::timeout(DEADLINE, async {
            while f
                .backend
                .list_conversations()
                .await
                .is_ok_and(|left| left.contains(&held.id))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .map_err(|_| "handed back, it didn't go at its lifetime")?;
        Ok(())
    }))
    .await
}
