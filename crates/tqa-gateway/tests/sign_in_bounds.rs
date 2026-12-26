//! GW-I-442: each store call of a sign-in and of the account answer is bounded by `io_timeout`, so the router's own
//! limit for the route counts every one of them. A request whose calls each stay within their bound is answered, never
//! cut off with a 504 after its work (a sign-in's session) was done. The store is slowed from the test: a trigger on the
//! session's insert, and holds of the users table from another connection. `password_seconds` holds for the fixture's own
//! set-up too: the tests give a password check 8 s, as 1 s was too little on a slow machine (24 Dec 2026), and the
//! store's times are long enough to pass the wrong sums all the same.
#[path = "support/fixture.rs"]
mod support;

use std::time::Duration;

use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult};

/// A spawned holder's result, sent back from its task.
type Sent<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Plain<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A holder's outcome, its error as the test's own.
async fn joined(task: tokio::task::JoinHandle<Sent<()>>) -> Plain<()> {
    match task.await? {
        Ok(()) => Ok(()),
        Err(error) => Err(error as Box<dyn std::error::Error>),
    }
}

/// How long a whole sign-in may take here, past the longest that is allowed (56 s): a broken one never hangs a test.
const ANSWERED_WITHIN: Duration = Duration::from_secs(90);

/// Waits until `sql` (a boolean query) holds, within [`ANSWERED_WITHIN`].
async fn until(pool: &PgPool, sql: &'static str, holds: bool) -> Sent<()> {
    let deadline = tokio::time::Instant::now() + ANSWERED_WITHIN;
    loop {
        let now: bool = sqlx::query_scalar(sql).fetch_one(pool).await?;
        if now == holds {
            return Ok(());
        }
        if tokio::time::Instant::now() > deadline {
            return Err(format!("never saw ({sql}) = {holds}").into());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Makes the session's insert sleep `seconds`, after its foreign key check took its lock on users.
async fn slow_session_insert(pool: &PgPool, seconds: f64) -> Plain<()> {
    // The test's own number, never input.
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION slow_session() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_sleep({seconds}); RETURN NEW; END $$; \
         CREATE TRIGGER zz_slow_session AFTER INSERT ON sessions FOR EACH ROW EXECUTE FUNCTION slow_session();"
    )))
    .execute(pool)
    .await?;
    Ok(())
}

/// Makes the activity mark sleep 5 s, and leaves it to be made.
async fn slow_activity_mark(pool: &PgPool) -> Plain<()> {
    sqlx::raw_sql(
        "UPDATE users SET last_active_at = NULL; \
         CREATE FUNCTION slow_mark() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_sleep(5); RETURN NEW; END $$; \
         CREATE TRIGGER zz_slow_mark BEFORE UPDATE OF last_active_at ON users FOR EACH ROW EXECUTE FUNCTION slow_mark();",
    )
    .execute(pool)
    .await?;
    Ok(())
}

// It asks of this test's own database: the others beside it on the server sleep in the same statements.
const INSERT_SLEEPING: &str = "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() \
                               AND query LIKE 'INSERT INTO sessions%' AND wait_event = 'PgSleep')";

/// Holds the users table for `held` once `after` holds (if given), from a connection of its own.
fn hold_users(
    pool: &PgPool,
    after: Option<(&'static str, bool)>,
    held: Duration,
) -> tokio::task::JoinHandle<Sent<()>> {
    let pool = pool.clone();
    tokio::spawn(async move {
        if let Some((sql, holds)) = after {
            until(&pool, sql, holds).await?;
        }
        let mut lock = pool.begin().await?;
        sqlx::query("LOCK TABLE users IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *lock)
            .await?;
        tokio::time::sleep(held).await;
        lock.commit().await?;
        Ok(())
    })
}

/// Ana's sign-in, with more time than the fixture's client gives a request.
fn sign_in(f: &Fixture) -> reqwest::RequestBuilder {
    f.client
        .post(f.url("/api/v1/auth/login"))
        .timeout(ANSWERED_WITHIN)
        .header("origin", f.origin())
        .json(&json!({"email": "ana@example.invalid", "password": f.password()}))
}

async fn sessions(pool: &PgPool, user: uuid::Uuid) -> Plain<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM sessions WHERE user_id = $1")
            .bind(user)
            .fetch_one(pool)
            .await?,
    )
}

// TEST: GW-I-442
/// The session's insert takes 12 s and the read after it 12 s, each within `io_timeout` 14 s, past the 22 s a sign-in
/// with `password_seconds` 8 was allowed when only its check was counted.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_442_a_sign_in_within_each_bound_is_not_cut_off(pool: PgPool) -> TestResult {
    support::run_configured(
        pool,
        None,
        "[limits]\nio_timeout=14\npassword_seconds=8\n",
        async |f| {
            f.admin().await?;
            let (ana, _) = f.member("ana@example.invalid").await?;
            slow_session_insert(&f.pool, 12.0).await?;
            // Queued while the insert sleeps, so it holds the table once the insert commits: the read after it waits.
            let holder = hold_users(
                &f.pool,
                Some((INSERT_SLEEPING, true)),
                Duration::from_secs(12),
            );
            let response = sign_in(f).send().await?;
            joined(holder).await?;
            assert_eq!(
                sessions(&f.pool, ana.id).await?,
                2,
                "the member's fixture session and this sign-in's"
            );
            assert_eq!(
                response.status(),
                200,
                "a sign-in that made its session is answered"
            );
            Ok(())
        },
    )
    .await
}

// TEST: GW-I-442
/// All three of a sign-in's store calls are counted: the account's read before the check waits 14 s, the session's
/// insert takes 14 s and the read after it 14 s, each within `io_timeout` 16 s, past the 40 s that counting two allows.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_442_a_sign_in_counts_its_account_read_too(pool: PgPool) -> TestResult {
    support::run_configured(
        pool,
        None,
        "[limits]\nio_timeout=16\npassword_seconds=8\n",
        async |f| {
            f.admin().await?;
            let (ana, _) = f.member("ana@example.invalid").await?;
            slow_session_insert(&f.pool, 14.0).await?;
            let mut first = f.pool.begin().await?;
            sqlx::query("LOCK TABLE users IN ACCESS EXCLUSIVE MODE")
                .execute(&mut *first)
                .await?;
            let second = hold_users(
                &f.pool,
                Some((INSERT_SLEEPING, true)),
                Duration::from_secs(14),
            );
            let asked = tokio::spawn(sign_in(f).send());
            tokio::time::sleep(Duration::from_secs(14)).await;
            first.commit().await?;
            let response = tokio::time::timeout(ANSWERED_WITHIN, asked).await???;
            joined(second).await?;
            assert_eq!(
                sessions(&f.pool, ana.id).await?,
                2,
                "the member's fixture session and this sign-in's"
            );
            assert_eq!(
                response.status(),
                200,
                "a sign-in that made its session is answered"
            );
            Ok(())
        },
    )
    .await
}

// TEST: GW-I-442
/// The account answer's store calls (the session, the activity mark, the reset notice) each stay within `io_timeout`
/// 8 s: the session's read waits out a 5 s hold, and the activity mark takes 5 s. Together they pass the 8 s every
/// request is allowed; `me` answers 200, never a 504. Each call has 3 s to spare: 0.8 s was too little on a loaded machine
/// (26 Dec 2026). A second hold can't stand for the slow mark: the read asks for the table twice, to be prepared and to
/// run, so it meets that hold too, or the answer is out before it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_442_the_account_answer_within_each_bound_is_not_cut_off(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "[limits]\nio_timeout=8\n", async |f| {
        f.admin().await?;
        let (_, cookie) = f.member("ana@example.invalid").await?;
        slow_activity_mark(&f.pool).await?;
        let mut first = f.pool.begin().await?;
        sqlx::query("LOCK TABLE users IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *first)
            .await?;
        let from = tokio::time::Instant::now();
        let asked = tokio::spawn({
            let client = f.client.clone();
            let url = f.url("/api/v1/auth/me");
            async move {
                let request = client.get(url).timeout(ANSWERED_WITHIN);
                request.header("cookie", cookie).send().await
            }
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        first.commit().await?;
        let response = tokio::time::timeout(ANSWERED_WITHIN, asked).await???;
        let took = from.elapsed();
        assert_eq!(
            response.status(),
            200,
            "the account answer, within each call's bound"
        );
        assert!(
            took > Duration::from_secs(8),
            "the calls weren't slow one after the other: {took:?}"
        );
        Ok(())
    })
    .await
}
