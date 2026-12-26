//! ADR-0039 section 6, amended 25 Dec 2026: a sign-in and the Desktop a person holds with it.
//! - GW-I-607: a sign-in doesn't run out while its person holds a Desktop: it is extended at the Take over and while they
//!   hold, by the installation's `session_ttl` and by 70 minutes at most, so an hour is left after the hand-back. Watching
//!   extends nothing, and a sign-in that had ended before the Take over isn't brought back.
//! - GW-I-608: a sign-in taken away ends the Take over within seconds, with `4401 unauthorized`: signed out in another
//!   tab, the password changed or reset, the person switched off. A database that doesn't answer ends none.
#[path = "support/outage.rs"]
mod outage;
#[path = "support/screen_page.rs"]
mod screen_page;
#[path = "support/fixture.rs"]
mod support;
#[path = "support/take_over.rs"]
mod take_over;

use futures::{SinkExt as _, StreamExt as _};
use reqwest::Method;
use screen_page::{KEY, binary, handshake};
use secrecy::SecretString;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, call};
use take_over::{Held, Result, closed_within, ended, hand_backs, holder, until_hand_backs};
use tokio_tungstenite::tungstenite::Message;
use tqa_types::{ClientFrame, ConversationId};
use uuid::Uuid;

const LEE: &str = "lee@example.invalid";
const HOUR: f64 = 3600.0;
/// The gateway looks every 10 s; twice that, for a loaded machine.
const LOOKED: Duration = Duration::from_secs(20);

/// Lee's sign-in on one browser, and a Desktop task of theirs.
struct Lee {
    user: Uuid,
    cookie: String,
    session: Uuid,
    task: ConversationId,
}

async fn lee(f: &Fixture) -> Result<Lee> {
    f.admin_once().await?;
    let (user, cookie) = f.member(LEE).await?;
    let session = sqlx::query_scalar("SELECT id FROM sessions WHERE user_id=$1")
        .bind(user.id)
        .fetch_one(&f.pool)
        .await?;
    let task = f.conversation(user.id).await?.id;
    Ok(Lee {
        user: user.id,
        cookie,
        session,
        task,
    })
}

impl Lee {
    /// Sets how long the sign-in still lasts, in seconds; below 0 it has ended.
    async fn lasts(&self, f: &Fixture, seconds: f64) -> TestResult {
        let set = sqlx::query(
            "UPDATE sessions SET expires_at=CURRENT_TIMESTAMP+make_interval(secs => $2) WHERE id=$1",
        )
        .bind(self.session)
        .bind(seconds)
        .execute(&f.pool)
        .await?;
        assert_eq!(set.rows_affected(), 1);
        Ok(())
    }

    /// How long it still lasts, in seconds; `None` once it is gone.
    async fn left(&self, f: &Fixture) -> Result<Option<f64>> {
        Ok(sqlx::query_scalar(
            "SELECT EXTRACT(EPOCH FROM expires_at-CURRENT_TIMESTAMP)::float8 FROM sessions WHERE id=$1",
        )
        .bind(self.session)
        .fetch_optional(&f.pool)
        .await?)
    }

    /// Waits until it lasts longer than `seconds`: what is left then.
    async fn until_lasts(&self, f: &Fixture, seconds: f64, wait: Duration) -> Result<f64> {
        let until = tokio::time::Instant::now() + wait;
        loop {
            let left = self.left(f).await?.ok_or("the sign-in is gone")?;
            if left > seconds {
                return Ok(left);
            }
            if tokio::time::Instant::now() >= until {
                return Err(
                    format!("the sign-in lasts {left} s, not more than {seconds} s").into(),
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// What the page's own reads are answered now.
    async fn answered(&self, f: &Fixture) -> Result<u16> {
        let answer = f.get("/api/v1/conversations", &self.cookie).await?;
        Ok(answer.status().as_u16())
    }

    /// Takes the Desktop over, its picture past the handshake.
    async fn holds(&self, f: &Fixture) -> Result<Held> {
        let mut held = take_over::take_over(f, &self.task, &self.cookie).await?;
        handshake(&mut held.page, &mut held.bridge).await?;
        types(&mut held).await?;
        Ok(held)
    }

    /// Sends a message, which waits for the hand-back.
    async fn says(&self, f: &Fixture, text: &str) -> TestResult {
        let path = format!("/api/v1/conversations/{}/messages", self.task);
        let accepted = f
            .action(&path, &self.cookie, Some("said"), &json!({"text": text}))
            .await?;
        assert_eq!(accepted.status(), 202);
        let body: Value = accepted.json().await?;
        assert_eq!(body["held"], json!(true), "{body}");
        Ok(())
    }
}

/// A key pressed on the page reaches the Desktop.
async fn types(held: &mut Held) -> TestResult {
    held.page.send(Message::Binary(KEY.to_vec().into())).await?;
    assert_eq!(binary(&mut held.bridge).await?, KEY);
    Ok(())
}

/// The message that waited is the agent's now.
async fn goes(held: &mut Held, expected: &str) -> TestResult {
    match held.runtime.action().await? {
        ClientFrame::UserMessage { text, .. } => assert_eq!(text, expected),
        other => return Err(format!("expected the held turn, got {other:?}").into()),
    }
    Ok(())
}

async fn hands_back(held: &mut Held) -> TestResult {
    held.page
        .send(Message::Text(r#"{"type":"hand_back"}"#.into()))
        .await?;
    assert_eq!(holder(&mut held.page).await?, "none");
    Ok(())
}

// TEST: GW-I-607
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_607_a_held_desktop_outlasts_the_sign_in_it_began_with(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let lee = lee(f).await?;
        // Taken over a few seconds before the end: extended at once, not only ten minutes later.
        lee.lasts(f, 8.0).await?;
        let mut held = lee.holds(f).await?;
        let left = lee.until_lasts(f, HOUR, LOOKED).await?;
        assert!(left <= HOUR + 600.0, "70 minutes at most, not {left} s");
        lee.says(f, "after the hand-back").await?;
        // Past the old end: the page's reads are answered, keys pass, the message waits, nothing was handed back.
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(lee.answered(f).await?, 200);
        types(&mut held).await?;
        let early = held.runtime.try_action(Duration::from_millis(500)).await?;
        assert!(early.is_none(), "{early:?}");
        assert_eq!(hand_backs(f, &lee.task).await?, []);
        // The person ends it: an hour is left, and nothing extends it any more.
        hands_back(&mut held).await?;
        goes(&mut held, "after the hand-back").await?;
        let left = lee.left(f).await?.ok_or("the sign-in is gone")?;
        assert!(left >= HOUR, "an hour after the hand-back, not {left} s");
        lee.lasts(f, 2.0).await?;
        tokio::time::sleep(Duration::from_secs(12)).await;
        assert_eq!(lee.answered(f).await?, 401);
        Ok(())
    })
    .await
}

// TEST: GW-I-607
/// The administrator's own choice counts: with a short `session_ttl` no more than that is ever left.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_607_a_short_session_ttl_stays_the_longest_there_is(pool: PgPool) -> TestResult {
    let short = "# fixture: top session_ttl=60";
    support::run_configured(pool, None, short, async |f| {
        let lee = lee(f).await?;
        let mut held = lee.holds(f).await?;
        // Held for longer than a whole `session_ttl`, looked at every second.
        for second in 0..75 {
            let left = lee.left(f).await?.ok_or("the sign-in is gone")?;
            assert!((1.0..=60.0).contains(&left), "{left} s at second {second}");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert_eq!(lee.answered(f).await?, 200);
        types(&mut held).await?;
        hands_back(&mut held).await?;
        // At least what is left between two extensions, and never more than the setting.
        let left = lee.left(f).await?.ok_or("the sign-in is gone")?;
        assert!(
            (20.0..=60.0).contains(&left),
            "{left} s after the hand-back"
        );
        tokio::time::sleep(Duration::from_secs_f64(left + 1.0)).await;
        assert_eq!(lee.answered(f).await?, 401);
        Ok(())
    })
    .await
}

// TEST: GW-I-607
/// A sign-in that lasts longer anyway isn't cut, and watching extends nothing: a control for each.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_607_a_longer_sign_in_isnt_cut_and_watching_extends_none(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let lee = lee(f).await?;
        let mut held = lee.holds(f).await?;
        tokio::time::sleep(Duration::from_secs(12)).await;
        let left = lee.left(f).await?.ok_or("the sign-in is gone")?;
        assert!(left > 23.0 * HOUR, "{left} s of 24 hours");
        hands_back(&mut held).await?;
        // Watching on, past the end: the screen that is only looked at ends with the sign-in (GW-I-460).
        lee.lasts(f, 3.0).await?;
        assert_eq!(
            closed_within(&mut held.page, LOOKED).await?,
            (4401, "unauthorized".to_owned())
        );
        assert!(lee.left(f).await?.is_some_and(|left| left < 0.0));
        assert_eq!(lee.answered(f).await?, 401);
        Ok(())
    })
    .await
}

// TEST: GW-I-607
/// A Take over by a sign-in that ended a while ago isn't one: closed, and the sign-in stays ended.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_607_a_take_over_revives_no_sign_in(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let lee = lee(f).await?;
        let mut held = lee.holds(f).await?;
        hands_back(&mut held).await?;
        lee.lasts(f, -60.0).await?;
        let _ = held
            .page
            .send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await;
        assert_eq!(
            closed_within(&mut held.page, LOOKED).await?,
            (4401, "unauthorized".to_owned())
        );
        assert_eq!(lee.answered(f).await?, 401);
        Ok(())
    })
    .await
}

// TEST: GW-I-607
/// The browser drops a cookie by a clock of its own, so the cookie outlasts every `session_ttl`; the stored sign-in alone
/// says when it ends.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_607_the_cookie_outlasts_the_sign_in(pool: PgPool) -> TestResult {
    let short = "# fixture: top session_ttl=60";
    support::run_configured(pool, None, short, async |f| {
        let lee = lee(f).await?;
        let body = json!({"email": LEE, "password": f.password()});
        let answer = f.post("/api/v1/auth/login", &body).await?;
        assert_eq!(answer.status(), 200);
        let cookie = answer.headers().get("set-cookie").ok_or("no cookie")?;
        let cookie = cookie.to_str()?.to_owned();
        assert!(cookie.contains("Max-Age=2678400"), "31 days");
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
        // The first browser still sends its cookie after the end: refused.
        assert_eq!(lee.answered(f).await?, 200);
        lee.lasts(f, -1.0).await?;
        assert_eq!(lee.answered(f).await?, 401);
        Ok(())
    })
    .await
}

/// How a sign-in is taken away from the person who holds a Desktop with it.
#[derive(Clone, Copy)]
enum Taken {
    SignedOut,
    PasswordChanged,
    ResetOnTheHost,
    SwitchedOff,
}

impl Taken {
    async fn away(self, f: &Fixture, lee: &Lee) -> TestResult {
        let fresh = format!("a new long passphrase {}", Uuid::now_v7().simple());
        let (who, method, path, body) = match self {
            // In another tab of the same browser.
            Self::SignedOut => (
                lee.cookie.clone(),
                Method::POST,
                "/api/v1/auth/logout".to_owned(),
                None,
            ),
            // On the person's phone.
            Self::PasswordChanged => (
                f.login(LEE).await?.1,
                Method::POST,
                "/api/v1/auth/password".to_owned(),
                Some(json!({"current_password": f.password(), "new_password": fresh})),
            ),
            // In a process of its own, which the gateway doesn't hear of.
            Self::ResetOnTheHost => {
                let cancel = tokio_util::sync::CancellationToken::new();
                let password = SecretString::from(fresh);
                tqa_gateway::reset_password_in(&f.pool, f.config(), LEE, password, &cancel).await?;
                return Ok(());
            }
            Self::SwitchedOff => (
                f.admin_once().await?.1,
                Method::PATCH,
                format!("/api/v1/users/{}", lee.user),
                Some(json!({"disabled": true})),
            ),
        };
        let key = Uuid::now_v7().to_string();
        let (status, answer) = call(f, method, &path, &who, (body, Some(&key))).await?;
        assert!((200..300).contains(&status), "{path}: {status} {answer}");
        Ok(())
    }
}

async fn taken_away(pool: PgPool, how: Taken) -> TestResult {
    support::run(pool, async |f| {
        let lee = lee(f).await?;
        let mut held = lee.holds(f).await?;
        how.away(f, &lee).await?;
        assert_eq!(
            closed_within(&mut held.page, LOOKED).await?,
            (4401, "unauthorized".to_owned())
        );
        let backs = until_hand_backs(f, &lee.task, 1, LOOKED).await?;
        assert_eq!(backs.len(), 1, "handed back once: {backs:?}");
        // Nothing typed later reaches the Desktop, and the sign-in doesn't come back.
        let _ = held.page.send(Message::Binary(KEY.to_vec().into())).await;
        while let Ok(Some(Ok(later))) =
            tokio::time::timeout(Duration::from_secs(1), held.bridge.next()).await
        {
            assert_ne!(later, Message::Binary(KEY.to_vec().into()));
        }
        tokio::time::sleep(Duration::from_secs(12)).await;
        assert_eq!(lee.left(f).await?, None);
        assert_eq!(lee.answered(f).await?, 401);
        Ok(())
    })
    .await
}

// TEST: GW-I-608
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_608_signed_out_in_another_tab_ends_the_take_over(pool: PgPool) -> TestResult {
    taken_away(pool, Taken::SignedOut).await
}

// TEST: GW-I-608
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_608_a_password_changed_elsewhere_ends_the_take_over(pool: PgPool) -> TestResult {
    taken_away(pool, Taken::PasswordChanged).await
}

// TEST: GW-I-608
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_608_a_password_reset_on_the_host_ends_the_take_over(pool: PgPool) -> TestResult {
    taken_away(pool, Taken::ResetOnTheHost).await
}

// TEST: GW-I-608
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_608_a_person_switched_off_loses_the_desktop(pool: PgPool) -> TestResult {
    taken_away(pool, Taken::SwitchedOff).await
}

// TEST: GW-I-608
/// Switching a person off ends their sandbox too, and its bridge may go first: the page is told that the person is signed
/// out, not that the Desktop isn't running, which it would wait for. The task's line keeps the cause.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_608_a_bridge_that_drops_first_hides_no_sign_out(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let lee = lee(f).await?;
        let mut held = lee.holds(f).await?;
        Taken::SwitchedOff.away(f, &lee).await?;
        held.bridge.close(None).await?;
        assert_eq!(
            closed_within(&mut held.page, LOOKED).await?,
            (4401, "unauthorized".to_owned())
        );
        assert_eq!(
            until_hand_backs(f, &lee.task, 1, LOOKED).await?,
            [ended("access_changed", None)]
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-608
/// The wait for a screen that reconnects is no hiding place either.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_608_signed_out_while_the_screen_reconnects(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let lee = lee(f).await?;
        let mut held = lee.holds(f).await?;
        held.bridge.close(None).await?;
        assert_eq!(holder(&mut held.page).await?, "you");
        Taken::SignedOut.away(f, &lee).await?;
        assert_eq!(
            closed_within(&mut held.page, LOOKED).await?,
            (4401, "unauthorized".to_owned())
        );
        assert_eq!(hand_backs(f, &lee.task).await?.len(), 1);
        Ok(())
    })
    .await
}

// TEST: GW-I-608
/// Nobody can be asked while the database is away: that takes nothing from anyone, also when the sign-in's time ends
/// meanwhile. Back again, it is extended, since the hold never stopped.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_608_a_database_that_is_away_ends_no_take_over(pool: PgPool) -> TestResult {
    let short = "# fixture: top session_ttl=60";
    support::run_configured(pool, None, short, async |f| {
        let lee = lee(f).await?;
        let mut held = lee.holds(f).await?;
        lee.lasts(f, 5.0).await?;
        outage::unavailable(f, async {
            tokio::time::sleep(Duration::from_secs(25)).await;
            types(&mut held).await
        })
        .await?;
        let left = lee.until_lasts(f, 1.0, Duration::from_secs(45)).await?;
        assert!(left <= 60.0, "{left}");
        types(&mut held).await?;
        assert_eq!(lee.answered(f).await?, 200);
        assert_eq!(hand_backs(f, &lee.task).await?, []);
        // And it judges again.
        Taken::SignedOut.away(f, &lee).await?;
        assert_eq!(
            closed_within(&mut held.page, LOOKED).await?,
            (4401, "unauthorized".to_owned())
        );
        Ok(())
    })
    .await
}
