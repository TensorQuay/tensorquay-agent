//! ADR-0039 section 6, amended 19 Dec 2026: a held screen's bridge that drops while the sandbox still runs.
//! - GW-I-502: a bridge that drops while the sandbox still runs doesn't end a Take over at once: the holder waits, told
//!   the screen is reconnecting, and a new bridge within the bound resumes the picture with control kept; another tab
//!   opened meanwhile is told at once who holds the screen and that it is reconnecting. The page's reader begins anew on
//!   the new bridge, as on a socket of its own: the screen's protocol keeps state for a whole connection (on the real
//!   stack, 23 Dec 2026, the first compressed picture couldn't be read, and the Take over ended).
#[path = "support/screen_page.rs"]
mod screen_page;
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;
#[path = "support/take_over.rs"]
mod take_over;

use futures::SinkExt;
use screen_page::{
    KEY, Result, Socket, UPDATE, binary, bridge, closed, control, handshake, holder, next, viewer,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, liveness};
use tokio_tungstenite::tungstenite::Message;
use tqa_sandbox::SandboxBackend;
use tqa_types::{ClientFrame, ConversationId};
use uuid::Uuid;

/// The test's bound for a bridge to come back, in place of the gateway's 60 s; the gateway gives a server's first words,
/// and a screen that came back to settle, a sixth of it.
const BRIDGE_BACK: std::time::Duration = std::time::Duration::from_secs(6);
const SET_ENCODINGS: [u8; 8] = [2, 0, 0, 1, 0, 0, 0, 0];
/// The page's answer once its reader of the screen begins anew.
const READY: &str = r#"{"type":"screen_ready"}"#;

/// The page and the sandbox through the handshake, and the page's encodings.
async fn picture(page: &mut Socket, sandbox: &mut Socket) -> TestResult {
    handshake(page, sandbox).await?;
    page.send(Message::Binary(SET_ENCODINGS.to_vec().into()))
        .await?;
    assert_eq!(binary(sandbox).await?, SET_ENCODINGS);
    Ok(())
}

/// The runtime's next bridge, the desktop's VNC server behind it: that one speaks first.
async fn back(f: &Fixture, task: &ConversationId) -> Result<Socket> {
    let mut again = bridge(f, task).await?;
    again
        .send(Message::Binary(b"RFB 003.008\n".to_vec().into()))
        .await?;
    Ok(again)
}

/// The runtime's next bridge while the VNC server is still away: it closes without a word.
async fn wordless(f: &Fixture, task: &ConversationId) -> TestResult {
    bridge(f, task).await?.close(None).await?;
    Ok(())
}

/// The page is told that the screen is back, before any byte of the new connection.
async fn screen_back(page: &mut Socket) -> TestResult {
    match next(page).await? {
        Message::Text(text) if text.as_str() == r#"{"type":"screen_back"}"# => Ok(()),
        other => Err(format!("expected the screen back, got {other:?}").into()),
    }
}

/// A desktop task held by its person with a picture, watched by a second tab; both bridges then drop from the runtime's
/// side, the sandbox still live, as when the desktop's VNC server ends and the runtime redials.
struct Cut {
    held: take_over::Held,
    second: Socket,
    task: ConversationId,
    cookie: String,
}

/// Room for the desktops one test's ends leave running (a desktop sandbox each).
const ROOMY: &str =
    "[sandbox]\nmax_live=8\n[admission]\nslots=8\nper_user=8\n[desktop]\nmax_sessions=8";

async fn cut(f: &Fixture) -> Result<Cut> {
    f.gateway.screen_bridge_wait_for_test(BRIDGE_BACK);
    let (owner, cookie) = f.admin_once().await?;
    let task = f.conversation(owner.id).await?;
    let mut held = take_over::take_over(f, &task.id, &cookie).await?;
    picture(&mut held.page, &mut held.bridge).await?;
    let mut second = viewer(f, task.id.as_str(), &cookie, f.origin()).await?;
    let second_bridge = bridge(f, &task.id).await?;
    assert_eq!(holder(&mut second).await?, "other");
    held.bridge.close(None).await?;
    drop(second_bridge);
    Ok(Cut {
        held,
        second,
        task: task.id,
        cookie,
    })
}

// TEST: GW-I-502
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_a_new_bridge_within_the_bound_resumes_the_picture_with_control_kept(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let Cut {
            mut held,
            mut second,
            task,
            cookie,
        } = cut(f).await?;
        // The holder stays, told the screen is reconnecting; the other tab is closed and retries, as today.
        assert_eq!(
            control(&mut held.page).await?,
            json!({"type": "control", "holder": "you", "reconnecting": true})
        );
        assert_eq!(
            closed(&mut second).await?,
            (4409, "screen_unavailable".to_owned())
        );
        // Back meanwhile, the other tab is told who holds the screen.
        let mut second = viewer(f, task.as_str(), &cookie, f.origin()).await?;
        assert_eq!(holder(&mut second).await?, "other");
        // Still taken over: a message waits, held.
        let accepted = f
            .action(
                &format!("/api/v1/conversations/{task}/messages"),
                &cookie,
                Some("during-the-wait"),
                &json!({"text": "after the screen is back"}),
            )
            .await?;
        assert_eq!(accepted.status(), 202);
        let body: Value = accepted.json().await?;
        assert_eq!(body["held"], json!(true), "{body}");
        // Keys sent now reach no bridge, and are never replayed.
        held.page.send(Message::Binary(KEY.to_vec().into())).await?;
        // The runtime's next bridges find the desktop's server still away: the page isn't told of them.
        wordless(f, &task).await?;
        wordless(f, &task).await?;
        // The next one reaches it: the page is told, and nothing of the new server comes before it is ready.
        let mut again = back(f, &task).await?;
        screen_back(&mut held.page).await?;
        // What the old reader still sends is dropped, up to the page's answer.
        held.page.send(Message::Binary(KEY.to_vec().into())).await?;
        held.page.send(Message::Text(READY.into())).await?;
        // Then both ends begin as on a socket of their own: the whole handshake, the page's encodings, the picture.
        assert_eq!(binary(&mut held.page).await?, b"RFB 003.008\n");
        assert_eq!(
            control(&mut held.page).await?,
            json!({"type": "control", "holder": "you"})
        );
        for (page_says, server_says) in [
            (b"RFB 003.008\n".to_vec(), vec![1, 1]),
            (vec![1], vec![0, 0, 0, 0]),
            (vec![0], b"init".to_vec()),
        ] {
            held.page
                .send(Message::Binary(page_says.clone().into()))
                .await?;
            // Shared, whatever the page asks: the filter begins anew too.
            let heard = if page_says == [0] { vec![1] } else { page_says };
            assert_eq!(binary(&mut again).await?, heard, "no key among it");
            again
                .send(Message::Binary(server_says.clone().into()))
                .await?;
            assert_eq!(binary(&mut held.page).await?, server_says);
        }
        held.page
            .send(Message::Binary(SET_ENCODINGS.to_vec().into()))
            .await?;
        assert_eq!(binary(&mut again).await?, SET_ENCODINGS);
        again.send(Message::Binary(UPDATE.to_vec().into())).await?;
        assert_eq!(binary(&mut held.page).await?, UPDATE);
        // Control kept: input passes again, and no notice was written; the message still waits.
        held.page.send(Message::Binary(KEY.to_vec().into())).await?;
        assert_eq!(binary(&mut again).await?, KEY);
        assert_eq!(take_over::hand_backs(f, &task).await?, []);
        assert!(
            held.runtime
                .try_action(std::time::Duration::from_millis(500))
                .await?
                .is_none()
        );
        // Past the bound, still nothing: the wait ended when the bridge came.
        tokio::time::sleep(BRIDGE_BACK).await;
        assert_eq!(take_over::hand_backs(f, &task).await?, []);
        // Settled since: its next drop is a wait of its own, and it comes back again.
        again.close(None).await?;
        assert_eq!(control(&mut held.page).await?["reconnecting"], json!(true));
        let _third = back(f, &task).await?;
        screen_back(&mut held.page).await?;
        held.page.send(Message::Text(READY.into())).await?;
        assert_eq!(binary(&mut held.page).await?, b"RFB 003.008\n");
        assert_eq!(
            control(&mut held.page).await?,
            json!({"type": "control", "holder": "you"})
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-502
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_no_bridge_within_the_bound_ends_the_take_over_as_bridge_lost(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let Cut {
            mut held,
            task,
            cookie,
            ..
        } = cut(f).await?;
        let accepted = f
            .action(
                &format!("/api/v1/conversations/{task}/messages"),
                &cookie,
                Some("during-the-wait"),
                &json!({"text": "after the screen is back"}),
            )
            .await?;
        assert_eq!(accepted.status(), 202);
        assert_eq!(
            control(&mut held.page).await?["reconnecting"],
            json!(true)
        );
        // A bridge with no server behind it is none: the page isn't told, and the wait doesn't begin again.
        tokio::time::sleep(BRIDGE_BACK / 3).await;
        wordless(f, &task).await?;
        let (code, reason) = take_over::closed_within(&mut held.page, BRIDGE_BACK).await?;
        assert_eq!((code, reason.as_str()), (4409, "screen_unavailable"));
        assert_eq!(
            take_over::hand_backs(f, &task).await?,
            [take_over::ended("bridge_lost", None)]
        );
        // Its length runs from the Take over to the wait's end.
        let seconds: i64 = sqlx::query_scalar(
            "SELECT seconds FROM screen_notices WHERE conversation_id = $1 AND kind = 'screen.handed_back'",
        )
        .bind(Uuid::parse_str(task.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert!(seconds >= i64::try_from(BRIDGE_BACK.as_secs())?, "{seconds}");
        match held.runtime.action().await? {
            ClientFrame::UserMessage { text, .. } => assert_eq!(text, "after the screen is back"),
            other => return Err(format!("expected the held turn, got {other:?}").into()),
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-502
// A server that greets and ends each time: the page begins anew each time, but it is one wait, so the held message goes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_a_screen_that_never_settles_doesnt_begin_the_wait_again(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let Cut { mut held, task, .. } = cut(f).await?;
        let began = std::time::Instant::now();
        let ending = async {
            while let Ok(mut again) = back(f, &task).await {
                tokio::time::sleep(BRIDGE_BACK / 20).await;
                let _ = again.close(None).await;
            }
            std::future::pending::<()>().await;
        };
        let page = async {
            let mut times = 0;
            loop {
                match next(&mut held.page).await? {
                    Message::Text(text) if text.as_str() == r#"{"type":"screen_back"}"# => {
                        times += 1;
                        held.page.send(Message::Text(READY.into())).await?;
                    }
                    Message::Close(_) => return Ok::<_, Box<dyn std::error::Error>>(times),
                    _ => {}
                }
            }
        };
        let times = tokio::select! {
            times = tokio::time::timeout(BRIDGE_BACK * 3, page) => times??,
            () = ending => 0,
        };
        assert!(times >= 2, "{times}");
        assert!(began.elapsed() < BRIDGE_BACK * 2, "{:?}", began.elapsed());
        assert_eq!(
            take_over::hand_backs(f, &task).await?,
            [take_over::ended("bridge_lost", None)]
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-502
// A bridge that opens and says nothing doesn't use the wait up: it is let go, and the next one is asked for.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_a_bridge_that_says_nothing_gives_way_to_the_next(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let Cut { mut held, task, .. } = cut(f).await?;
        assert_eq!(control(&mut held.page).await?["reconnecting"], json!(true));
        let mut silent = bridge(f, &task).await?;
        let _again = back(f, &task).await?;
        screen_back(&mut held.page).await?;
        assert!(binary(&mut silent).await.is_err(), "let go");
        Ok(())
    })
    .await
}

// TEST: GW-I-502
// A page left open from an earlier release doesn't know how to begin anew: its Take over ends as the screen lost, and it
// isn't left before a picture that never moves.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_a_page_that_never_begins_anew_is_told_the_screen_is_lost(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let Cut { mut held, task, .. } = cut(f).await?;
        assert_eq!(control(&mut held.page).await?["reconnecting"], json!(true));
        let mut again = back(f, &task).await?;
        screen_back(&mut held.page).await?;
        let (code, reason) = take_over::closed_within(&mut held.page, BRIDGE_BACK * 3).await?;
        assert_eq!((code, reason.as_str()), (4409, "screen_unavailable"));
        assert_eq!(
            take_over::hand_backs(f, &task).await?,
            [take_over::ended("bridge_lost", None)]
        );
        // The new bridge is let go too.
        assert!(binary(&mut again).await.is_err());
        Ok(())
    })
    .await
}

// TEST: GW-I-502
// Within the wait the other ends win as they would have, each once, never also bridge_lost.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_within_the_wait_the_other_ends_say_their_own_cause(pool: PgPool) -> TestResult {
    // Each end is a task of its own and the earlier ones' desktops keep running: room for all of them.
    support::run_configured(pool, None, ROOMY, async |f| {
        // The page closes.
        let Cut { held, task, .. } = cut(f).await?;
        drop(held.page);
        assert_eq!(
            take_over::until_hand_backs(f, &task, 1, BRIDGE_BACK).await?,
            [take_over::ended("page_closed", None)]
        );
        // Hand back.
        let Cut { mut held, task, .. } = cut(f).await?;
        held.page
            .send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        assert_eq!(
            take_over::until_hand_backs(f, &task, 1, BRIDGE_BACK).await?,
            [take_over::ended("hand_back", None)]
        );
        // Hand back while the page is asked to begin anew on the bridge that came.
        let Cut { mut held, task, .. } = cut(f).await?;
        let _again = back(f, &task).await?;
        assert_eq!(control(&mut held.page).await?["reconnecting"], json!(true));
        screen_back(&mut held.page).await?;
        held.page
            .send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        assert_eq!(
            take_over::until_hand_backs(f, &task, 1, BRIDGE_BACK).await?,
            [take_over::ended("hand_back", None)]
        );
        // The sandbox lost.
        let Cut { held, task, .. } = cut(f).await?;
        let lost = f.backend.list().await?.pop().ok_or("the sandbox")?;
        f.backend.lose(&lost).await?;
        drop(held.runtime);
        assert_eq!(
            take_over::until_hand_backs(f, &task, 1, BRIDGE_BACK).await?,
            [take_over::ended("sandbox_ended", Some("lost"))]
        );
        drop(held.page);
        // The share withdrawn.
        f.gateway.screen_bridge_wait_for_test(BRIDGE_BACK);
        let w = shared_files::world(f).await?;
        let mut taken = take_over::take_over(f, &w.lees, &w.lee.cookie).await?;
        picture(&mut taken.page, &mut taken.bridge).await?;
        taken.bridge.close(None).await?;
        w.take_back(f, shared_files::Change::Removed).await?;
        assert_eq!(
            take_over::until_hand_backs(f, &w.lees, 1, BRIDGE_BACK).await?,
            [take_over::ended("access_changed", None)]
        );
        // Past the bound, none of them also became bridge_lost.
        tokio::time::sleep(BRIDGE_BACK * 2).await;
        let lost: i64 =
            sqlx::query_scalar("SELECT count(*) FROM screen_notices WHERE ended = 'bridge_lost'")
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(lost, 0);
        Ok(())
    })
    .await
}

// TEST: GW-I-502
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_a_restart_within_the_wait_says_restart(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, "", async |f| {
        let Cut { held, task, .. } = cut(f).await?;
        f.restart().await?;
        drop(held);
        // The restart's notice, waited for: it is written as the gateway starts again, not at a known moment.
        assert_eq!(
            take_over::until_hand_backs(f, &task, 1, liveness()).await?,
            [take_over::ended("restart", None)]
        );
        // Past the wait's bound it is still the only one: the dropped bridge never also became `bridge_lost`.
        tokio::time::sleep(BRIDGE_BACK * 2).await;
        assert_eq!(
            take_over::hand_backs(f, &task).await?,
            [take_over::ended("restart", None)]
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-502
// Control: with nobody holding the screen, a dropped bridge closes every viewer at once, as before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_502_with_nobody_holding_a_dropped_bridge_closes_at_once(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        f.gateway.screen_bridge_wait_for_test(BRIDGE_BACK);
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        take_over::desktop(f, &task.id).await?;
        let _runtime = f.runtime(&task).await?;
        let mut page = viewer(f, task.id.as_str(), &cookie, f.origin()).await?;
        let mut sandbox = bridge(f, &task.id).await?;
        assert_eq!(holder(&mut page).await?, "none");
        handshake(&mut page, &mut sandbox).await?;
        sandbox.close(None).await?;
        assert_eq!(
            closed(&mut page).await?,
            (4409, "screen_unavailable".to_owned())
        );
        assert_eq!(take_over::hand_backs(f, &task.id).await?, []);
        Ok(())
    })
    .await
}
