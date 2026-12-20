//! GW-I-542 (ADR-0039 section 6): the person never has control of a Desktop before their Take over's notice is stored.
//! The notice was stored after control was granted, by a task a stop of the gateway doesn't wait for: a stop in between
//! left no notice, so the next start didn't know the screen was held and could end the Desktop at its lifetime. Each
//! case holds the notice's insert with a lock of the test's own on the notices.
#[path = "support/held_desktop.rs"]
#[allow(dead_code)] // The shared harness: this target takes over by hand.
mod held_desktop;
#[path = "support/fixture.rs"]
mod support;
use futures::{SinkExt, StreamExt};
use held_desktop::{Socket, bridge, desktop, until_holder, viewer};
use sqlx::{PgPool, Postgres, Transaction};
use std::time::{Duration, Instant};
use support::{Fixture, TestResult};
use tokio_tungstenite::tungstenite::Message;

type Error = Box<dyn std::error::Error>;

/// The longest the gateway waits for the cancelled run's reset before it grants control (`screen::relay::RESET_WAIT`).
const BOUND: Duration = Duration::from_secs(10);
/// The bound, less what a slow computer's timers may take off it.
const EARLIEST: Duration = Duration::from_millis(9500);
/// Desktop sessions on.
const CONFIG: &str = "[admission]\nslots=4\nper_user=4\n[desktop]\nmax_sessions=1";
const NOTICE: &str = "%INSERT INTO screen_notices%";

/// A pool of the test's own, beside the gateway's.
async fn side_pool(f: &Fixture) -> Result<PgPool, Error> {
    Ok(sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*f.pool.connect_options()).clone())
        .await?)
}

/// The notices, held: a notice's insert waits until the transaction ends; reading them doesn't.
async fn hold_notices(side: &PgPool) -> Result<Transaction<'static, Postgres>, Error> {
    let mut held = side.begin().await?;
    sqlx::query("LOCK TABLE screen_notices IN SHARE MODE")
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// Waits until a statement like `pattern` waits for a lock.
async fn until_waits(side: &PgPool, pattern: &str) -> TestResult {
    let started = Instant::now();
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock' AND query LIKE $1)",
    )
    .bind(pattern)
    .fetch_one(side)
    .await?
    {
        if started.elapsed() > Duration::from_secs(30) {
            return Err(format!("no statement like {pattern:?} came to wait for a lock").into());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

/// Whether `message` is a control frame naming `holder`.
fn names(message: &Message, holder: &str) -> Result<bool, Error> {
    let Message::Text(text) = message else {
        return Ok(false);
    };
    let value: serde_json::Value = serde_json::from_str(text)?;
    Ok(value["type"] == "control" && value["holder"] == holder)
}

/// Whether a control frame naming `holder` comes within `within`.
async fn holder_within(page: &mut Socket, holder: &str, within: Duration) -> Result<bool, Error> {
    let read = async {
        while let Some(message) = page.next().await {
            if names(&message?, holder)? {
                return Ok::<bool, Error>(true);
            }
        }
        Err("the screen closed".into())
    };
    match tokio::time::timeout(within, read).await {
        Ok(result) => result,
        Err(_) => Ok(false),
    }
}

async fn taken_over_notices(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT count(*) FROM screen_notices WHERE kind = 'screen.taken_over'")
        .fetch_one(pool)
        .await
}

/// A Desktop task with its runtime, its screen open on the page and the runtime's bridge.
async fn screen(f: &Fixture) -> Result<(Socket, Socket, support::runtime::Runtime), Error> {
    let (user, cookie) = f.admin().await?;
    let task = f.conversation(user.id).await?;
    desktop(f, &task.id).await?;
    let runtime = f.runtime(&task).await?;
    let page = viewer(f, &task.id, &cookie).await?;
    let bridge = bridge(f, &task.id).await?;
    Ok((page, bridge, runtime))
}

// TEST: GW-I-542
/// While the notice waits to be stored, nobody is given control; once it is stored, the person is.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_542_control_waits_for_the_take_overs_notice(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (mut page, _bridge, _runtime) = screen(f).await?;
        let side = side_pool(f).await?;
        let held = hold_notices(&side).await?;
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_waits(&side, NOTICE).await?;
        assert!(
            !holder_within(&mut page, "you", Duration::from_secs(2)).await?,
            "control came before the Take over's notice was stored"
        );
        assert_eq!(taken_over_notices(&f.pool).await?, 0);
        held.rollback().await?;
        until_holder(&mut page, "you").await?;
        assert_eq!(
            taken_over_notices(&f.pool).await?,
            1,
            "the notice is stored"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-542
/// A notice that can't be stored within the bound doesn't keep the person from the screen: control comes at the bound,
/// counted from the press. (The notice is then given up at the store's own 10 s bound: the gap that remains.)
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_542_control_comes_at_the_bound_while_the_notice_waits(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (mut page, _bridge, _runtime) = screen(f).await?;
        let side = side_pool(f).await?;
        let held = hold_notices(&side).await?;
        let pressed = Instant::now();
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_waits(&side, NOTICE).await?;
        assert!(
            holder_within(&mut page, "you", BOUND + Duration::from_secs(3)).await?,
            "no control at the bound"
        );
        let after = pressed.elapsed();
        assert!(
            after >= EARLIEST,
            "control came after {after:?}, before the bound and before the notice"
        );
        assert_eq!(
            taken_over_notices(&f.pool).await?,
            0,
            "the notice still waits"
        );
        held.rollback().await?;
        Ok(())
    })
    .await
}

/// The kind of the task's latest Take over or hand-back notice, in the order a start reads them (`held_at_the_stop`).
async fn latest_kind(pool: &PgPool) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT kind FROM screen_notices WHERE kind IN ('screen.taken_over', 'screen.handed_back') \
         ORDER BY at DESC, id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
}

// TEST: GW-I-542
/// The Take over's notice held for a moment: when control comes, it is stored; handed back at once, the hand-back is the
/// latest notice, so a start never takes the Desktop for a held one and the page shows them in order.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_542_a_hand_back_at_once_is_the_latest_notice(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        let (mut page, _bridge, _runtime) = screen(f).await?;
        let side = side_pool(f).await?;
        let held = hold_notices(&side).await?;
        page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
            .await?;
        until_waits(&side, NOTICE).await?;
        let release = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            held.rollback().await
        };
        let (control, release) = tokio::join!(
            async {
                until_holder(&mut page, "you").await?;
                // Read the moment control comes, before anything else is let go.
                Ok::<i64, Error>(taken_over_notices(&f.pool).await?)
            },
            release
        );
        release?;
        assert_eq!(
            control?, 1,
            "control came before the Take over's notice was stored"
        );
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
        tokio::time::timeout(Duration::from_secs(10), async {
            while latest_kind(&f.pool).await?.as_deref() != Some("screen.handed_back") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<(), sqlx::Error>(())
        })
        .await??;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            latest_kind(&f.pool).await?.as_deref(),
            Some("screen.handed_back"),
            "the Take over's notice came after the hand-back's"
        );
        Ok(())
    })
    .await
}

/// The advisory lock the test's trigger makes a Take over's notice wait for.
const TAKE_OVER_LOCK: i64 = 4_610_544;

/// A Take over's notice, and only that kind, waits at its insert while the test holds [`TAKE_OVER_LOCK`], and is stamped
/// when it is let go: as when the Take over's cancel of the run is slow, which on a real runtime takes up to the reset's
/// wait. A lock on the whole table would hold the hand-back's notice too, and let the two go in the order they came.
async fn hold_take_over_notices(
    f: &Fixture,
    side: &PgPool,
) -> Result<Transaction<'static, Postgres>, Error> {
    sqlx::query(
        "CREATE FUNCTION test_take_over_waits() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
         IF NEW.kind = 'screen.taken_over' THEN \
         PERFORM pg_advisory_xact_lock_shared(4610544); NEW.at := clock_timestamp(); END IF; \
         RETURN NEW; END $$",
    )
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "CREATE TRIGGER test_take_over_waits BEFORE INSERT ON screen_notices \
         FOR EACH ROW EXECUTE FUNCTION test_take_over_waits()",
    )
    .execute(&f.pool)
    .await?;
    let mut held = side.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(TAKE_OVER_LOCK)
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// The task's Take over and hand-back notices, in the page's order.
async fn in_order(pool: &PgPool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT kind FROM screen_notices WHERE kind IN ('screen.taken_over', 'screen.handed_back') ORDER BY at, id",
    )
    .fetch_all(pool)
    .await
}

/// Takes the screen over with the Take over's notice held, ends it before control comes (`end`), lets the notice go a
/// moment later, and returns the notices once both are stored.
async fn ended_before_control(f: &Fixture, end: &str) -> Result<Vec<String>, Error> {
    let (mut page, _bridge, _runtime) = screen(f).await?;
    let side = side_pool(f).await?;
    let held = hold_take_over_notices(f, &side).await?;
    page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
        .await?;
    until_waits(&side, NOTICE).await?;
    if end == "hand_back" {
        page.send(Message::Text(r#"{"type":"hand_back"}"#.into()))
            .await?;
        until_holder(&mut page, "none").await?;
    } else {
        page.close(None).await?;
    }
    // Time for a hand-back's notice that doesn't wait to be stored: well within the reset's wait.
    tokio::time::sleep(Duration::from_secs(1)).await;
    held.rollback().await?;
    let started = Instant::now();
    loop {
        let kinds = in_order(&f.pool).await?;
        if kinds.len() >= 2 {
            return Ok(kinds);
        }
        if started.elapsed() > Duration::from_secs(15) {
            return Err(format!("the notices weren't both stored: {kinds:?}").into());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// TEST: GW-I-544
/// A hand-back before control came waits for its Take over's notice: the page shows the Take over first, and a start
/// reads the hand-back as the latest, so the Desktop isn't taken for a held one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_544_a_hand_back_before_control_comes_after_the_take_over(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        assert_eq!(
            ended_before_control(f, "hand_back").await?,
            ["screen.taken_over", "screen.handed_back"],
            "the hand-back's notice was stored before its Take over's"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-544
/// The same with the page closed right after the press: its hand-back (`socket_closed`) comes after the Take over.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_544_a_page_closed_before_control_comes_after_the_take_over(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, CONFIG, async |f| {
        assert_eq!(
            ended_before_control(f, "close").await?,
            ["screen.taken_over", "screen.handed_back"],
            "the closed page's notice was stored before its Take over's"
        );
        Ok(())
    })
    .await
}
