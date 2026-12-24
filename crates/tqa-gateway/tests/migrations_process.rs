//! GW-I-512: the real program during its start-up migrations, as a child process. In its container the gateway is
//! process 1: nothing it doesn't handle itself ends it there, and a stop that it ignores ends in SIGKILL after the
//! grace period, when no clean-up of its own runs.
//!
//! - a start killed (SIGKILL) during a long migration leaves nothing behind that the next start waits for: the server
//!   ends the killed start's migration session on its own, and the next start is through in a few seconds;
//! - SIGTERM during the start ends it as a stop: the process exits by itself with 0, within about 2 s, and doesn't
//!   just die of the signal (outside a container an unhandled SIGTERM kills the process; as process 1 it would be
//!   ignored).
//!
//! A migration is made slow as in `db_migrations_tests.rs`: sqlx's table made first, with a trigger that sleeps at
//! the middle migration's row.
use sqlx::PgPool;
use std::{
    os::unix::process::ExitStatusExt,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use tqa_gateway::MIGRATOR;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// sqlx's bookkeeping table and a trigger that sleeps at the middle migration's row for as long as `test_slow` says
/// (set with [`middle_takes`]: an UPDATE of another table, so it never waits for a migration in progress).
async fn slow_middle(pool: &PgPool, long: &str) -> TestResult {
    let middle = MIGRATOR
        .migrations
        .get(MIGRATOR.migrations.len() / 2)
        .ok_or("there are migrations")?
        .version;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE TABLE _sqlx_migrations (
            version BIGINT PRIMARY KEY,
            description TEXT NOT NULL,
            installed_on TIMESTAMPTZ NOT NULL DEFAULT now(),
            success BOOLEAN NOT NULL,
            checksum BYTEA NOT NULL,
            execution_time BIGINT NOT NULL
        );
        CREATE TABLE test_slow (seconds float8 NOT NULL);
        INSERT INTO test_slow VALUES ({long});
        CREATE FUNCTION test_slow_migration() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            PERFORM pg_sleep(CASE WHEN NEW.version = {middle} THEN (SELECT seconds FROM test_slow) ELSE 0 END);
            RETURN NEW;
        END $$;
        CREATE TRIGGER test_slow_migration BEFORE INSERT ON _sqlx_migrations
            FOR EACH ROW EXECUTE FUNCTION test_slow_migration();"
    )))
    .execute(pool)
    .await?;
    Ok(())
}

async fn middle_takes(pool: &PgPool, seconds: f64) -> TestResult {
    sqlx::query("UPDATE test_slow SET seconds = $1")
        .bind(seconds)
        .execute(pool)
        .await?;
    Ok(())
}

async fn applied(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
        .fetch_one(pool)
        .await
}

/// Waits until the middle migration runs: every one before it is recorded, and a gateway session sleeps.
async fn until_the_middle_runs(pool: &PgPool) -> TestResult {
    let before = i64::try_from(MIGRATOR.migrations.len() / 2)?;
    let deadline = Instant::now() + Duration::from_mins(2);
    loop {
        let sleeping: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE application_name = 'tqa-gateway' AND wait_event = 'PgSleep' AND datname = current_database()",
        )
        .fetch_one(pool)
        .await?;
        if applied(pool).await.unwrap_or(0) >= before && sleeping > 0 {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("the middle migration never ran".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `tqa-gateway <dir>/gateway.toml` on the test's own database. The database URL is a secret: never printed.
fn gateway(
    pool: &PgPool,
    dir: &Path,
    io_timeout: u64,
) -> Result<tokio::process::Child, Box<dyn std::error::Error>> {
    let mut url = url::Url::parse(&std::env::var("TQA_DATABASE_URL")?)?;
    let options = pool.connect_options();
    url.set_path(&format!(
        "/{}",
        options
            .get_database()
            .ok_or("the test's database has a name")?
    ));
    std::fs::write(dir.join("models.toml"), "routes = []\n")?;
    std::fs::write(
        dir.join("gateway.toml"),
        format!(
            "listen='127.0.0.1:0'\npublic_origin='https://gateway.example'\nmodels_path='{}'\n\
             [storage]\nroot='{}'\n[limits]\nio_timeout={io_timeout}\n",
            dir.join("models.toml").display(),
            dir.join("storage").display()
        ),
    )?;
    // Its log (stdout) and its last error line (stderr), together.
    let log = std::fs::File::create(dir.join("gateway.log"))?;
    Ok(
        tokio::process::Command::new(env!("CARGO_BIN_EXE_tqa-gateway"))
            .arg(dir.join("gateway.toml"))
            .env("TQA_DATABASE_URL", String::from(url))
            .env("TQA_INSTALL_KEY_FILE", dir.join("install.key"))
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .kill_on_drop(true)
            .spawn()?,
    )
}

// TEST: GW-I-512
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_512_a_start_killed_during_a_long_migration_leaves_nothing_to_wait_for(
    pool: PgPool,
) -> TestResult {
    let dir = tempfile::tempdir()?;
    slow_middle(&pool, "30").await?;
    let mut first = gateway(&pool, dir.path(), 10)?;
    until_the_middle_runs(&pool).await?;
    first.kill().await?;
    // The next start's middle migration is quick: only what the killed one left could hold it up (sqlx's lock).
    middle_takes(&pool, 0.0).await?;
    let began = Instant::now();
    let mut second = gateway(&pool, dir.path(), 10)?;
    let all = i64::try_from(MIGRATOR.migrations.len())?;
    while applied(&pool).await.unwrap_or(0) < all {
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "the next start waited for the killed one's migration"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    second.kill().await?;
    Ok(())
}

// TEST: GW-I-512
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_512_sigterm_during_the_start_ends_it(pool: PgPool) -> TestResult {
    let dir = tempfile::tempdir()?;
    slow_middle(&pool, "30").await?;
    let mut child = gateway(&pool, dir.path(), 10)?;
    until_the_middle_runs(&pool).await?;
    let pid = child.id().ok_or("the gateway runs")?;
    let sent = Instant::now();
    let kill = tokio::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .await?;
    assert!(kill.success());
    let status = tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .map_err(|_| "the gateway went on after SIGTERM")??;
    assert_eq!(
        status.signal(),
        None,
        "the gateway died of the signal instead of ending its start itself"
    );
    assert!(
        sent.elapsed() < Duration::from_secs(3),
        "{:?}",
        sent.elapsed()
    );
    // A stop someone asked for isn't a failure: it ends as a stop does once the gateway serves.
    assert_eq!(
        status.code(),
        Some(0),
        "a stop during the start ended as a failure"
    );
    let log = std::fs::read_to_string(dir.path().join("gateway.log"))?;
    assert!(
        !log.lines()
            .any(|line| line.starts_with("tqa-gateway:") || line.contains(r#""level":"ERROR""#)),
        "the stop wrote an error line: {log}"
    );
    Ok(())
}

// TEST: GW-I-512
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_512_a_waiting_start_takes_over_when_the_migrating_one_is_killed(
    pool: PgPool,
) -> TestResult {
    // B waits behind A's long migration for longer than three of its io_timeouts would allow without A's work; then
    // A is killed, and B goes on by itself and finishes.
    let (dir_a, dir_b) = (tempfile::tempdir()?, tempfile::tempdir()?);
    slow_middle(&pool, "60").await?;
    let mut a = gateway(&pool, dir_a.path(), 10)?;
    until_the_middle_runs(&pool).await?;
    let mut b = gateway(&pool, dir_b.path(), 2)?;
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(b.try_wait()?.is_none(), "B gave up while A was at work");
    // Quick for B before A is killed; A sleeps on the 60 s it has read. The server ends a killed client's session within
    // 2 s, at once if its next check falls there: B then has the lock and reads what the middle takes.
    middle_takes(&pool, 0.0).await?;
    a.kill().await?;
    let (began, all) = (Instant::now(), i64::try_from(MIGRATOR.migrations.len())?);
    while applied(&pool).await.unwrap_or(0) < all {
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "B didn't take over"
        );
        assert!(b.try_wait()?.is_none(), "B ended instead of taking over");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    b.kill().await?;
    Ok(())
}
