//! ADR-0039 section 6, amended 19 Dec 2026: a held screen's bridge that drops while the sandbox still runs.
//! - GW-I-502: a bridge that drops while the sandbox still runs doesn't end a Take over at once: the holder waits, told
//!   the screen is reconnecting, and a new bridge within the bound resumes the picture with control kept; another tab
//!   opened meanwhile is told at once who holds the screen and that it is reconnecting.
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
    KEY, Result, Socket, UPDATE, binary, bridge, closed, control, handshake, holder, viewer,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, liveness};
use tokio_tungstenite::tungstenite::Message;
use tqa_sandbox::SandboxBackend;
use tqa_types::{ClientFrame, ConversationId};
use uuid::Uuid;

/// The test's bound for a bridge to come back, in place of the gateway's 60 s.
const BRIDGE_BACK: std::time::Duration = std::time::Duration::from_secs(3);
const SET_ENCODINGS: [u8; 8] = [2, 0, 0, 1, 0, 0, 0, 0];
const WIDTH: [u8; 2] = [0x04, 0x00];
const HEIGHT: [u8; 2] = [0x03, 0x00];

/// The page and the sandbox through the handshake, and the page's encodings.
async fn picture(page: &mut Socket, sandbox: &mut Socket) -> TestResult {
    handshake(page, sandbox).await?;
    page.send(Message::Binary(SET_ENCODINGS.to_vec().into()))
        .await?;
    assert_eq!(binary(sandbox).await?, SET_ENCODINGS);
    Ok(())
}

/// The test plays the desktop's VNC server on a new bridge: the gateway answers its handshake for the page, then asks
/// with the page's own encodings for the whole picture. What it sends the new bridge, in order.
async fn served_again(bridge: &mut Socket) -> Result<Vec<Vec<u8>>> {
    let mut heard = Vec::new();
    bridge
        .send(Message::Binary(b"RFB 003.008\n".to_vec().into()))
        .await?;
    heard.push(binary(bridge).await?);
    bridge.send(Message::Binary(vec![1, 1].into())).await?;
    heard.push(binary(bridge).await?);
    bridge
        .send(Message::Binary(vec![0, 0, 0, 0].into()))
        .await?;
    heard.push(binary(bridge).await?);
    let mut init = [WIDTH.as_slice(), HEIGHT.as_slice()].concat();
    init.extend([32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
    init.extend([0, 0, 0, 4]);
    init.extend(b"desk");
    bridge.send(Message::Binary(init.into())).await?;
    heard.push(binary(bridge).await?);
    heard.push(binary(bridge).await?);
    Ok(heard)
}

/// A desktop task held by its person with a picture, watched by a second tab; both bridges then drop from the runtime's
/// side, the sandbox still live, as when the desktop's VNC server ends and the runtime redials.
struct Cut {
    held: take_over::Held,
    second: Socket,
    task: ConversationId,
    cookie: String,
}

/// Room for the four desktops one test's ends leave running (a desktop sandbox each).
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
        // The runtime's next bridge: the holder's picture resumes on it.
        let mut again = bridge(f, &task).await?;
        let heard = served_again(&mut again).await?;
        let mut full = vec![3, 0, 0, 0, 0, 0];
        full.extend(WIDTH);
        full.extend(HEIGHT);
        assert_eq!(
            heard,
            [
                b"RFB 003.008\n".to_vec(),
                vec![1],
                vec![1],
                SET_ENCODINGS.to_vec(),
                full
            ],
            "the handshake for the page, its encodings, the whole picture; no key"
        );
        assert_eq!(
            control(&mut held.page).await?,
            json!({"type": "control", "holder": "you"})
        );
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
        let (code, reason) = take_over::closed_within(&mut held.page, BRIDGE_BACK * 3).await?;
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
