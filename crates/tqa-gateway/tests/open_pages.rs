//! GW-I-460: an open page ends with the right to look. There are two kinds of end.
//! - Taken away: a person signs out, changes their password in another browser, has it reset (on the host or by a link) or
//!   is switched off, or their API token is revoked. Everything that credential holds open ends within 10 s: the task's
//!   and the channel's event streams, the Desktop screen (looked at or held, a held one handed back) and the web preview's
//!   link.
//! - Time ran out: the session or the token passed its time. The same ends, but never a Desktop the person holds: while
//!   they do, their session doesn't run out, and nothing of it ends (GW-I-607).
//!
//! Nothing stored after an end is sent, and no key pressed after it reaches the Desktop. A database that doesn't answer
//! ends nothing. Other people's pages, and the person's other browser where it keeps
//! its session, go on. A channel's stream also ends for an administrator made a member and for someone removed from it.
//! Taking back a share ends nothing of the person's own (a task's stream and screen were only ever its owner's).
#[path = "support/files_api.rs"]
mod files_api;
#[path = "support/open_pages.rs"]
mod open_pages;
#[path = "support/outage.rs"]
mod outage;
#[path = "support/fixture.rs"]
mod support;

use open_pages::{
    Credential, Feed, Feeds, LEE, Open, WITHIN, cookie_of, dial, done, holder, never_paired,
    unread, viewer, world,
};
use reqwest::Method;
use secrecy::SecretString;
use serde_json::json;
use sqlx::PgPool;
use std::time::Duration;
use support::TestResult;

// TEST: GW-I-460
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_signing_out_ends_what_that_browser_has_open(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::all(f, &w, &w.laptop).await?;
        let phone = Feeds::open(f, &w, &w.task, &Credential::cookie(&w.phone)).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        let path = "/api/v1/auth/logout";
        done(f, cookie_of(&w.laptop), Method::POST, path, None).await?;
        open.must_be_gone(f, &w, &[&phone, &kim]).await
    })
    .await
}

// TEST: GW-I-460
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_password_changed_elsewhere_ends_the_other_browsers(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::all(f, &w, &w.laptop).await?;
        let phone = Feeds::open(f, &w, &w.task, &Credential::cookie(&w.phone)).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        let change = json!({"current_password": f.password(), "new_password": fresh()});
        let path = "/api/v1/auth/password";
        done(f, &w.phone, Method::POST, path, Some(change)).await?;
        open.must_be_gone(f, &w, &[&phone, &kim]).await
    })
    .await
}

fn fresh() -> String {
    format!("a new long passphrase {}", uuid::Uuid::now_v7().simple())
}

// TEST: GW-I-460
/// The reset runs in a process of its own on the host, so nothing inside the gateway hears of it: here it is called on
/// the database alone, as that process does.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_reset_on_the_host_ends_every_browser(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::all(f, &w, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        let password = SecretString::from(fresh());
        let cancel = tokio_util::sync::CancellationToken::new();
        tqa_gateway::reset_password_in(&f.pool, f.config(), LEE, password, &cancel).await?;
        open.must_be_gone(f, &w, &[&kim]).await
    })
    .await
}

// TEST: GW-I-460
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_switching_a_person_off_ends_every_browser(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::all(f, &w, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        let path = format!("/api/v1/users/{}", w.lee.id);
        let off = json!({"disabled": true});
        done(f, &w.admin, Method::PATCH, &path, Some(off)).await?;
        open.must_be_gone(f, &w, &[&kim]).await
    })
    .await
}

// TEST: GW-I-460
/// The laptop's session alone passes its time, nothing held with it; the phone's goes on.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_session_past_its_time_ends_what_it_has_open(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::looking(f, &w, &w.laptop).await?;
        let phone = Feeds::open(f, &w, &w.task, &Credential::cookie(&w.phone)).await?;
        w.laptop_lasts(f, -1.0).await?;
        open.must_be_gone(f, &w, &[&phone]).await
    })
    .await
}

/// An API token's connections, the token revoked or past its time; Lee's browser stays.
async fn with_a_token(pool: PgPool, revoked: bool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let body = json!({"name": "script", "expires_in_days": 1});
        let made = done(f, &w.phone, Method::POST, "/api/v1/tokens", Some(body)).await?;
        let token = Credential::token(made["token"].as_str().ok_or("token")?);
        let id = made["id"].as_str().ok_or("id")?;
        let open = if revoked {
            Open::all(f, &w, &token).await?
        } else {
            Open::looking(f, &w, &token).await?
        };
        let phone = Feeds::open(f, &w, &w.task, &Credential::cookie(&w.phone)).await?;
        if revoked {
            let path = format!("/api/v1/tokens/{id}");
            done(f, &w.phone, Method::DELETE, &path, None).await?;
        } else {
            sqlx::query("UPDATE api_tokens SET expires_at=CURRENT_TIMESTAMP-INTERVAL '1 second' WHERE user_id=$1")
                .bind(w.lee.id)
                .execute(&f.pool)
                .await?;
        }
        open.must_be_gone(f, &w, &[&phone]).await
    })
    .await
}

// TEST: GW-I-460
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_revoked_token_ends_what_it_has_open(pool: PgPool) -> TestResult {
    with_a_token(pool, true).await
}

// TEST: GW-I-460
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_token_past_its_time_ends_what_it_has_open(pool: PgPool) -> TestResult {
    with_a_token(pool, false).await
}

// TEST: GW-I-460
/// The screen is asked for, its sandbox hasn't dialled yet, and the person signs out: the dial that comes then must not
/// give them the Desktop.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_screen_still_waiting_is_checked_again_when_it_opens(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let mut page = viewer(f, &w.task, &w.laptop).await?;
        // The gateway has the viewer waiting before the sign-out.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let path = "/api/v1/auth/logout";
        done(f, cookie_of(&w.laptop), Method::POST, path, None).await?;
        // A dial with nobody waiting may stay unanswered, so it runs beside the look at the page.
        let (wrong, _sandbox) = tokio::join!(
            async {
                tokio::time::sleep(WITHIN).await;
                never_paired(&mut page).await
            },
            dial(f, &w.task)
        );
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        Ok(())
    })
    .await
}

/// A transaction in which every question about people waits, those about their open pages among them. What a sandbox's
/// dial asks doesn't.
async fn hold_the_answers(
    f: &support::Fixture,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
    let mut held = f.pool.begin().await?;
    sqlx::query("LOCK TABLE users IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *held)
        .await?;
    Ok(held)
}

// TEST: GW-I-460
/// The sandbox comes after the sign-out and before the gateway knows of it: the waiting screen isn't given the Desktop,
/// not for a moment.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_waiting_screen_opens_only_once_the_answer_is_there(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let mut page = viewer(f, &w.task, &w.laptop).await?;
        // The gateway has the viewer waiting before the sign-out.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let held = hold_the_answers(f).await?;
        // As signing out on the laptop does: Lee signed in there first.
        let gone = sqlx::query(
            "DELETE FROM sessions WHERE token_hash = \
             (SELECT token_hash FROM sessions WHERE user_id = $1 ORDER BY created_at LIMIT 1)",
        )
        .bind(w.lee.id)
        .execute(&f.pool)
        .await?;
        assert_eq!(gone.rows_affected(), 1);
        let _sandbox = dial(f, &w.task).await?;
        // Less than a look waits for its answer, so that this one gets it.
        tokio::time::sleep(Duration::from_secs(1)).await;
        held.rollback().await?;
        tokio::time::sleep(WITHIN).await;
        let wrong = never_paired(&mut page).await;
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// A control: nobody signed out, and no answer comes at all. That says nothing about anyone, so the screen opens, later.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_waiting_screen_opens_without_an_answer(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let mut page = viewer(f, &w.task, &w.laptop).await?;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let held = hold_the_answers(f).await?;
        let _sandbox = dial(f, &w.task).await?;
        holder(&mut page, "none").await?;
        held.rollback().await?;
        Ok(())
    })
    .await
}

/// Lee's stream of Kim's channel after Lee lost sight of it: nothing later, ended, and not found when opened again.
async fn lost_sight(
    f: &support::Fixture,
    w: &open_pages::World,
    feed: &Feed,
    kim: &Feeds,
) -> TestResult {
    tokio::time::sleep(WITHIN).await;
    // Looked at before the next message: that message would wake the stream, and it must not need one.
    let ended = feed.ended();
    w.say(f, 2, "later").await?;
    kim.alive("later").await?;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let mut wrong = feed.gone(f, "channel stream", &w.laptop, 404).await?;
    if !ended {
        wrong.push("channel stream: open until the channel's next message".to_owned());
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

// TEST: GW-I-460
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_removed_from_a_channel_its_stream_ends(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let feed = Feed::channel(f, &w.channel, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        w.say(f, 1, "before").await?;
        feed.until("before").await?;
        let path = format!("/api/v1/channels/{}/members/user/{}", w.channel, w.lee.id);
        done(f, &w.kim, Method::DELETE, &path, None).await?;
        lost_sight(f, &w, &feed, &kim).await
    })
    .await
}

// TEST: GW-I-460
/// An administrator sees every channel. Made a member, Lee keeps the session but not the channels Lee isn't in.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_an_administrator_made_a_member_loses_the_channels_of_others(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let member = format!("/api/v1/channels/{}/members/user/{}", w.channel, w.lee.id);
        done(f, &w.kim, Method::DELETE, &member, None).await?;
        let account = format!("/api/v1/users/{}", w.lee.id);
        let role = |role: &str| Some(json!({"role": role}));
        done(f, &w.admin, Method::PATCH, &account, role("admin")).await?;
        let feed = Feed::channel(f, &w.channel, &w.laptop).await?;
        let own = Feed::task(f, &w.task, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        w.say(f, 1, "before").await?;
        feed.until("before").await?;
        done(f, &w.admin, Method::PATCH, &account, role("member")).await?;
        lost_sight(f, &w, &feed, &kim).await?;
        own.until("later").await?;
        assert!(!own.ended(), "Lee's own task goes on");
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// A control: Kim shares a workspace with Lee and takes the share back. Lee's own task in it, the channel and Lee's
/// screen stay open; the preview link of Kim's task, which the share allowed, is refused.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_share_taken_back_ends_only_what_it_allowed(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let page = b"<!doctype html><p>Kim's page</p>".to_vec();
        let kims = files_api::task_with(f, &w.kim, &[("index.html", page)]).await?;
        let path = format!("/api/v1/conversations/{kims}");
        let read = done(f, &w.kim, Method::GET, &path, None).await?;
        let workspace = read["workspace_id"].as_str().ok_or("id")?.to_owned();
        let shares = format!("/api/v1/workspaces/{workspace}/shares");
        let share = json!({"email": LEE, "access": "write"});
        done(f, &w.kim, Method::PUT, &shares, Some(share)).await?;
        let lee = cookie_of(&w.laptop);
        let body = json!({"title": "Shared", "model_route": "local", "workspace_id": workspace});
        let made = done(f, lee, Method::POST, "/api/v1/conversations", Some(body)).await?;
        let shared: tqa_types::ConversationId = made["id"].as_str().ok_or("id")?.parse()?;
        let in_it = Feeds::open(f, &w, &shared, &w.laptop).await?;
        let site = format!("/api/v1/conversations/{kims}/site");
        let minted = json!({"folder": "uploads"});
        let minted = done(f, lee, Method::POST, &site, Some(minted)).await?;
        let link = f.url(minted["url"].as_str().ok_or("url")?);
        assert_eq!(f.client.get(&link).send().await?.status(), 200);
        done(
            f,
            &w.kim,
            Method::DELETE,
            &format!("{shares}/{}", w.lee.id),
            None,
        )
        .await?;
        tokio::time::sleep(WITHIN).await;
        w.say(f, 1, "later").await?;
        let later = support::frame(1, "later");
        f.gateway.events().append(&shared, later).await?;
        in_it.alive("later").await?;
        let status = f.client.get(&link).send().await?.status();
        assert!(status == 403 || status == 404, "Kim's preview: {status}");
        Ok(())
    })
    .await
}

/// Longer than the gateway goes between two looks at the open pages, twice over.
const AWAY: Duration = Duration::from_secs(8);

// TEST: GW-I-460
/// Nobody can be asked whether the credential still holds while the database is away. Nothing new can be stored then
/// either, so every page waits: a short outage must not sign everybody's pages out.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_an_outage_of_the_database_ends_no_page(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let laptop = Feeds::open(f, &w, &w.task, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        w.say(f, 1, "before").await?;
        laptop.alive("before").await?;
        outage::unavailable(f, async {
            tokio::time::sleep(AWAY).await;
            Ok(())
        })
        .await?;
        w.say(f, 2, "later").await?;
        laptop.alive("later").await?;
        kim.alive("later").await
    })
    .await
}

// TEST: GW-I-460
/// After the outage the pages are looked at again: signing out ends them as ever.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_after_an_outage_signing_out_still_ends_them(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::all(f, &w, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        outage::unavailable(f, async {
            tokio::time::sleep(AWAY).await;
            Ok(())
        })
        .await?;
        let path = "/api/v1/auth/logout";
        done(f, cookie_of(&w.laptop), Method::POST, path, None).await?;
        open.must_be_gone(f, &w, &[&kim]).await
    })
    .await
}

// TEST: GW-I-460
/// Switching a person off may end their sandbox too, and it may be gone first: the page is told that the person is signed
/// out, not that the Desktop isn't running, which it would wait for.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_sandbox_that_ends_first_hides_no_sign_out(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let mut page = viewer(f, &w.task, &w.laptop).await?;
        let sandbox = dial(f, &w.task).await?;
        holder(&mut page, "none").await?;
        let path = format!("/api/v1/users/{}", w.lee.id);
        let off = Some(json!({"disabled": true}));
        done(f, &w.admin, Method::PATCH, &path, off).await?;
        drop(sandbox);
        tokio::time::sleep(WITHIN).await;
        let wrong = never_paired(&mut page).await;
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// A control: the database answers, but the question about the sessions fails for a while. That says nothing about anyone,
/// so no page ends for it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_look_that_fails_ends_no_page(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let laptop = Feeds::open(f, &w, &w.task, &w.laptop).await?;
        w.say(f, 1, "before").await?;
        laptop.alive("before").await?;
        for (from, to) in [("sessions", "sessions_away"), ("sessions_away", "sessions")] {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {from} RENAME TO {to}"
            )))
            .execute(&f.pool)
            .await?;
            tokio::time::sleep(AWAY).await;
        }
        w.say(f, 2, "later").await?;
        laptop.alive("later").await
    })
    .await
}

/// Waits until a statement waits for a lock.
async fn until_one_waits(pool: &PgPool) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(pool)
            .await?;
            if waiting > 0 {
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "no statement came to wait for a lock")?
}

// TEST: GW-I-460
/// The stream's request has shown its session when that session is signed out, and only then does the stream open: noting
/// when the person was last active, which comes between the two, waits for their row here.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_stream_that_opens_behind_the_sign_out_ends_too(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        sqlx::query("UPDATE users SET last_active_at = NULL WHERE id = $1")
            .bind(w.lee.id)
            .execute(&f.pool)
            .await?;
        let mut held = f.pool.begin().await?;
        sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
            .bind(w.lee.id)
            .execute(&mut *held)
            .await?;
        let out = async {
            until_one_waits(&f.pool).await?;
            // As signing out on the laptop does: Lee signed in there first.
            let gone = sqlx::query(
                "DELETE FROM sessions WHERE token_hash = \
                 (SELECT token_hash FROM sessions WHERE user_id = $1 ORDER BY created_at LIMIT 1)",
            )
            .bind(w.lee.id)
            .execute(&f.pool)
            .await?;
            assert_eq!(gone.rows_affected(), 1);
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (feed, signed_out) = tokio::join!(Feed::task(f, &w.task, &w.laptop), out);
        signed_out?;
        let feed = feed?;
        tokio::time::sleep(WITHIN).await;
        w.say(f, 1, "later").await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let wrong = feed.gone(f, "task stream", &w.laptop, 401).await?;
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// A long log waits for a page that reads slowly when its session is signed out. What had left the gateway arrives, the
/// rest doesn't; Lee's other browser gets the log to its end.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_frames_that_wait_at_the_sign_out_arent_sent(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        // 12 MB, in one page of the log: far more than the connection takes by itself (4 MB on Linux).
        let line = "x".repeat(30 * 1024);
        for batch in 0..4_u64 {
            let numbers = batch * 100 + 1..=(batch + 1) * 100;
            let frames = numbers.map(|n| support::frame(n, &format!("event {n} of 400 {line}")));
            f.gateway
                .events()
                .append_batch(&w.task, frames.collect())
                .await?;
        }
        // With its first event the gateway has the whole page of the log.
        let laptop = Feed::waiting(f, &w.task, &w.laptop, "event 1 of 400 ").await?;
        let path = "/api/v1/auth/logout";
        done(f, cookie_of(&w.laptop), Method::POST, path, None).await?;
        tokio::time::sleep(WITHIN).await;
        let seen = unread(laptop).await?;
        let whole = seen.contains("event 400 of 400 ");
        assert!(!whole, "signed out, it still got the whole log");
        let phone = Feed::task(f, &w.task, &Credential::cookie(&w.phone)).await?;
        phone.until("event 400 of 400 ").await
    })
    .await
}

// TEST: GW-I-460
/// A control: Lee is in the channel as well, so being an administrator no more takes nothing of it away.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_an_administrator_made_a_member_keeps_their_own_channels(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let account = format!("/api/v1/users/{}", w.lee.id);
        let role = |role: &str| Some(json!({"role": role}));
        done(f, &w.admin, Method::PATCH, &account, role("admin")).await?;
        let laptop = Feeds::open(f, &w, &w.task, &w.laptop).await?;
        w.say(f, 1, "before").await?;
        laptop.alive("before").await?;
        done(f, &w.admin, Method::PATCH, &account, role("member")).await?;
        tokio::time::sleep(WITHIN).await;
        w.say(f, 2, "later").await?;
        laptop.alive("later").await
    })
    .await
}

// TEST: GW-I-460
/// A task has at most eight previews. Those of a session that ended count no more.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_previews_that_ended_leave_room_for_new_ones(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let site = format!("/api/v1/conversations/{}/site", w.task);
        let folder = (Some(json!({"folder": "uploads"})), None);
        let lee = cookie_of(&w.laptop);
        for _ in 0..8 {
            done(f, lee, Method::POST, &site, folder.0.clone()).await?;
        }
        let (status, refused) = support::call(f, Method::POST, &site, lee, folder.clone()).await?;
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &json!("site_passes_limit"))
        );
        done(f, lee, Method::POST, "/api/v1/auth/logout", None).await?;
        tokio::time::sleep(WITHIN).await;
        let (_, again) = f.login(LEE).await?;
        let (status, made) = support::call(f, Method::POST, &site, &again, folder).await?;
        assert_eq!(status, 201, "{made}");
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// Two tabs of one browser share its session. Closing one takes nothing from the other, and signing out ends the other.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_one_of_two_tabs_closed_the_other_still_ends(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let closed = Feeds::open(f, &w, &w.task, &w.laptop).await?;
        let tab = Feeds::open(f, &w, &w.task, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        drop(closed);
        tokio::time::sleep(Duration::from_secs(1)).await;
        w.say(f, 1, "before").await?;
        tab.alive("before").await?;
        let path = "/api/v1/auth/logout";
        done(f, cookie_of(&w.laptop), Method::POST, path, None).await?;
        tokio::time::sleep(WITHIN).await;
        w.say(f, 2, "later").await?;
        kim.alive("later").await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut wrong = tab.task.gone(f, "task stream", &w.laptop, 401).await?;
        wrong.extend(
            tab.channel
                .gone(f, "channel stream", &w.laptop, 401)
                .await?,
        );
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// A reset link an administrator made, used in the gateway itself: every browser of the person ends.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_reset_link_used_ends_every_browser(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::all(f, &w, &w.laptop).await?;
        let kim = Feeds::open(f, &w, &w.kims, &Credential::cookie(&w.kim)).await?;
        let path = format!("/api/v1/users/{}/password-reset", w.lee.id);
        let made = done(f, &w.admin, Method::POST, &path, None).await?;
        let link = made["link"].as_str().ok_or("link")?;
        let token = link.rsplit('/').next().ok_or("token")?;
        let body = json!({"token": token, "new_password": fresh()});
        let used = f.post("/api/v1/password-resets/accept", &body).await?;
        assert!(used.status().is_success(), "{}", used.status());
        open.must_be_gone(f, &w, &[&kim]).await
    })
    .await
}

// TEST: GW-I-460
/// Time runs out while Lee holds the Desktop on the laptop: nothing of the laptop ends, as its session goes on with the
/// hold. Handed back, it still lasts; past its time after that, all of it ends.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_time_ends_nothing_while_a_desktop_is_held(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let mut open = Open::all(f, &w, &w.laptop).await?;
        w.laptop_lasts(f, 5.0).await?;
        tokio::time::sleep(WITHIN).await;
        w.say(f, 2, "past the old end").await?;
        open.alive(f, &w, "past the old end").await?;
        let mut holding = open.holding.take().ok_or("a held screen")?;
        holding.types().await?;
        holding.hand_back().await?;
        open.alive(f, &w, "past the old end").await?;
        w.laptop_lasts(f, -1.0).await?;
        open.must_be_gone(f, &w, &[]).await?;
        assert_eq!(
            holding.closed().await,
            Some((4401, "unauthorized".to_owned())),
            "handed back, it is only looked at"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// An API token isn't extended, since its owner chose its last day. Past it the streams, the watched screen and the
/// preview end, and the Desktop held with it doesn't; revoked, that ends too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_a_token_past_its_time_leaves_the_held_desktop(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let body = json!({"name": "script", "expires_in_days": 1});
        let made = done(f, &w.phone, Method::POST, "/api/v1/tokens", Some(body)).await?;
        let token = Credential::token(made["token"].as_str().ok_or("token")?);
        let mut open = Open::all(f, &w, &token).await?;
        let mut holding = open.holding.take().ok_or("a held screen")?;
        sqlx::query(
            "UPDATE api_tokens SET expires_at=CURRENT_TIMESTAMP-INTERVAL '1 second' WHERE user_id=$1",
        )
        .bind(w.lee.id)
        .execute(&f.pool)
        .await?;
        open.must_be_gone(f, &w, &[]).await?;
        holding.types().await?;
        let id = made["id"].as_str().ok_or("id")?;
        let path = format!("/api/v1/tokens/{id}");
        done(f, &w.phone, Method::DELETE, &path, None).await?;
        tokio::time::sleep(WITHIN).await;
        assert_eq!(
            holding.closed().await,
            Some((4401, "unauthorized".to_owned()))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-460
/// The right to look isn't the right to run: after a plain sign-out Lee's agent works on, and what it did meanwhile is
/// there when Lee signs in again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_460_signing_out_ends_no_agent(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let open = Open::looking(f, &w, &w.laptop).await?;
        let path = "/api/v1/auth/logout";
        done(f, cookie_of(&w.laptop), Method::POST, path, None).await?;
        open.must_be_gone(f, &w, &[]).await?;
        assert!(f.gateway.runtime_linked_for_test(&w.task), "still at work");
        let (_, again) = f.login(LEE).await?;
        let back = Feed::task(f, &w.task, &Credential::cookie(&again)).await?;
        back.until("later").await
    })
    .await
}

/// The database is asked nothing about open pages, once a look that was under way is over.
async fn nothing_is_asked(f: &support::Fixture) -> TestResult {
    tokio::time::sleep(Duration::from_secs(5)).await;
    let before = f.gateway.looks_for_test();
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(f.gateway.looks_for_test(), before);
    Ok(())
}

// TEST: GW-I-624
/// One question for everybody, however many lines are open, and none once nothing is.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_624_many_open_lines_are_one_question(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let mut lines = Vec::new();
        for token in 0..10 {
            let body = json!({"name": format!("script {token}"), "expires_in_days": 1});
            let made = done(f, &w.phone, Method::POST, "/api/v1/tokens", Some(body)).await?;
            let who = Credential::token(made["token"].as_str().ok_or("token")?);
            for _ in 0..20 {
                lines.push(Feed::task(f, &w.task, &who).await?);
            }
        }
        let before = f.gateway.looks_for_test();
        tokio::time::sleep(Duration::from_secs(9)).await;
        let looks = f.gateway.looks_for_test() - before;
        assert!((2..=4).contains(&looks), "{looks} questions in 9 s");
        // All of one token's lines end together, and nobody else's.
        sqlx::query(
            "UPDATE api_tokens SET revoked_at=CURRENT_TIMESTAMP WHERE user_id=$1 AND name='script 0'",
        )
        .bind(w.lee.id)
        .execute(&f.pool)
        .await?;
        tokio::time::sleep(WITHIN).await;
        assert!(lines[..20].iter().all(Feed::ended));
        assert!(!lines[20..].iter().any(Feed::ended));
        // Nothing open: nothing asked.
        drop(lines);
        nothing_is_asked(f).await?;
        // A preview's link is asked about while somebody loads from it, and no more once it is unused for its time.
        let site = format!("/api/v1/conversations/{}/site", w.task);
        let folder = Some(json!({"folder": "uploads"}));
        done(f, &w.phone, Method::POST, &site, folder).await?;
        let before = f.gateway.looks_for_test();
        tokio::time::sleep(Duration::from_secs(7)).await;
        assert!(f.gateway.looks_for_test() > before, "a link in use");
        f.gateway.previews_unused_for_test();
        nothing_is_asked(f).await
    })
    .await
}
