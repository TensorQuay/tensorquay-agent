//! The start-up migrations on a slow database (GW-I-504 to GW-I-509). Today every migration of a start shares one
//! `io_timeout` (10 s by default), the migration connection keeps the pool's `statement_timeout` of `io_timeout`, and
//! so does sqlx's wait for another gateway's migration lock: on a busy disk a new installation's gateway exited while
//! each migration was still making progress.
//!
//! How a migration is made slow without touching a checked-in one: before the gateway starts, the test makes sqlx's
//! own bookkeeping table `_sqlx_migrations` with sqlx's exact columns (sqlx then only finds it there) and puts a
//! `BEFORE INSERT` trigger on it that sleeps. sqlx inserts a migration's row inside that migration's transaction, so
//! each migration takes longer, still commits on its own, and its row is the progress a reader sees.
//!
//! - GW-I-504: many migrations that are slow together, each well within `io_timeout`: the gateway starts;
//! - GW-I-505: a start cut off part-way: the next start goes on where it stopped, and keeps what the first one did;
//! - GW-I-506: one migration that alone needs longer than `io_timeout`: the gateway starts;
//! - GW-I-507: a database that answers nothing in the middle of the migrations, and one whose table stays locked by
//!   a session that does nothing: the start still ends, and names its step (GW-U-060 stays true);
//! - GW-I-508: another gateway that migrates for longer than `io_timeout` is waited for; a holder of the migrations'
//!   lock that makes no progress ends the start by name;
//! - GW-I-509: a start cut off during a long statement stops that statement, so the next start doesn't wait for it.
use super::connect;
use crate::{GatewayConfig, GatewayError, GatewaySecrets, MIGRATOR};
use secrecy::SecretString;
use sqlx::{Connection, PgConnection, PgPool};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{
        TcpListener, TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
};
use tokio_util::sync::CancellationToken;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A test never waits longer than this for one start.
const START_BOUND: Duration = Duration::from_secs(90);

fn config(io_timeout: u64) -> Result<GatewayConfig, GatewayError> {
    GatewayConfig::from_toml(&format!(
        "listen='127.0.0.1:0'\npublic_origin='https://gateway.example'\nmodels_path='models.toml'\n\
         [storage]\nroot='/gateway-storage'\n[limits]\nio_timeout={io_timeout}\n"
    ))
}

/// The test's own database, reached directly or through `via`. The URL is a secret: it is never printed.
fn secrets(
    pool: &PgPool,
    via: Option<SocketAddr>,
) -> Result<GatewaySecrets, Box<dyn std::error::Error>> {
    let mut url = url::Url::parse(&std::env::var("TQA_DATABASE_URL")?)?;
    let options = pool.connect_options();
    let database = options
        .get_database()
        .ok_or("the test's database has a name")?;
    url.set_path(&format!("/{database}"));
    if let Some(proxy) = via {
        url.set_host(Some("127.0.0.1"))
            .map_err(|_| "the proxy's host")?;
        url.set_port(Some(proxy.port()))
            .map_err(|()| "the proxy's port")?;
    }
    Ok(GatewaySecrets::new(
        SecretString::from(String::from(url)),
        None,
    )?)
}

/// Where the test's database server listens.
async fn upstream() -> Result<SocketAddr, Box<dyn std::error::Error>> {
    let url = url::Url::parse(&std::env::var("TQA_DATABASE_URL")?)?;
    let host = url.host_str().ok_or("the database URL names a host")?;
    let port = url.port().unwrap_or(5432);
    tokio::net::lookup_host((host, port))
        .await?
        .next()
        .ok_or_else(|| "the database host resolves".into())
}

/// sqlx's bookkeeping table, made first with sqlx's own columns, and a trigger that sleeps `each` seconds at each
/// migration's row, `long` seconds at `version`'s.
async fn slow_migrations(pool: &PgPool, each: &str, version: i64, long: &str) -> TestResult {
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE TABLE _sqlx_migrations (
            version BIGINT PRIMARY KEY,
            description TEXT NOT NULL,
            installed_on TIMESTAMPTZ NOT NULL DEFAULT now(),
            success BOOLEAN NOT NULL,
            checksum BYTEA NOT NULL,
            execution_time BIGINT NOT NULL
        );
        CREATE FUNCTION test_slow_migration() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            PERFORM pg_sleep(CASE WHEN NEW.version = {version} THEN {long} ELSE {each} END);
            RETURN NEW;
        END $$;
        CREATE TRIGGER test_slow_migration BEFORE INSERT ON _sqlx_migrations
            FOR EACH ROW EXECUTE FUNCTION test_slow_migration();"
    )))
    .execute(pool)
    .await?;
    Ok(())
}

async fn applied(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
        .fetch_one(pool)
        .await
}

fn all() -> Result<i64, Box<dyn std::error::Error>> {
    Ok(i64::try_from(MIGRATOR.migrations.len())?)
}

/// The migration in the middle: those before it are done when it runs, those after it still wait.
fn middle() -> Result<i64, Box<dyn std::error::Error>> {
    Ok(MIGRATOR
        .migrations
        .get(MIGRATOR.migrations.len() / 2)
        .ok_or("there are migrations")?
        .version)
}

/// Waits until at least `count` migrations are done. Its error is a `String`, so a spawned watcher can send it.
async fn until_applied(pool: &PgPool, count: i64) -> Result<(), String> {
    let deadline = Instant::now() + START_BOUND;
    while applied(pool).await.map_err(|error| error.to_string())? < count {
        if Instant::now() > deadline {
            return Err(format!("{count} migrations were never done"));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

// TEST: GW-I-504
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_504_migrations_slow_together_each_making_progress_let_the_gateway_start(
    pool: PgPool,
) -> TestResult {
    // 0.05 s at each migration's row: with about a hundred migrations, several times the 1 s `io_timeout` in all,
    // while no migration comes near it.
    slow_migrations(&pool, "0.05", -1, "0").await?;
    let began = Instant::now();
    let started = tokio::time::timeout(
        START_BOUND,
        connect(
            &config(1)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )
    .await?;
    let took = began.elapsed();
    let gateway = started.map_err(|error| {
        format!("the gateway exited after {took:?} with every migration making progress: {error:?}")
    })?;
    gateway.close().await;
    assert!(
        took > Duration::from_secs(1),
        "the migrations took longer than io_timeout in all, else this case proves nothing: {took:?}"
    );
    assert_eq!(applied(&pool).await?, all()?);
    Ok(())
}

// TEST: GW-I-505
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_505_a_start_cut_off_part_way_is_taken_up_where_it_stopped(
    pool: PgPool,
) -> TestResult {
    slow_migrations(&pool, "0.05", -1, "0").await?;
    // The first start is cut off once ten migrations are done, as when the gateway's process is stopped then: its
    // future is dropped, and with it the migration connection.
    let cancel = CancellationToken::new();
    let cut = cancel.clone();
    let watched = pool.clone();
    let watcher = tokio::spawn(async move {
        let result = until_applied(&watched, 10).await;
        cut.cancel();
        result
    });
    let first = tokio::time::timeout(
        START_BOUND,
        connect(&config(60)?, &secrets(&pool, None)?, &cancel),
    )
    .await?;
    watcher.await??;
    let Err(error) = first else {
        return Err("the first start was never cut off".into());
    };
    assert!(matches!(error, GatewayError::Cancelled), "{error:?}");
    // What the first start did: whole migrations only, the first ones in order, none of them failed.
    let done: Vec<(i64, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT version, installed_on FROM _sqlx_migrations WHERE success ORDER BY version",
    )
    .fetch_all(&pool)
    .await?;
    let failed: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE NOT success")
        .fetch_one(&pool)
        .await?;
    assert_eq!(failed, 0);
    assert!(
        done.len() >= 10 && i64::try_from(done.len())? < all()?,
        "{}",
        done.len()
    );
    let order: Vec<i64> = MIGRATOR
        .migrations
        .iter()
        .take(done.len())
        .map(|migration| migration.version)
        .collect();
    assert_eq!(
        done.iter().map(|(version, _)| *version).collect::<Vec<_>>(),
        order
    );
    // The next start, on a disk that is quick again, goes on from there.
    sqlx::raw_sql("DROP TRIGGER test_slow_migration ON _sqlx_migrations")
        .execute(&pool)
        .await?;
    let second = tokio::time::timeout(
        START_BOUND,
        connect(
            &config(10)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )
    .await?
    .map_err(|error| format!("the start after a cut-off one exited: {error:?}"))?;
    second.close().await;
    assert_eq!(applied(&pool).await?, all()?);
    let kept: Vec<(i64, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT version, installed_on FROM _sqlx_migrations WHERE version <= $1 ORDER BY version",
    )
    .bind(done.last().map_or(0, |(version, _)| *version))
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        kept, done,
        "the first start's migrations are kept as they were, never run again"
    );
    Ok(())
}

// TEST: GW-I-506
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_506_one_migration_longer_than_io_timeout_lets_the_gateway_start(
    pool: PgPool,
) -> TestResult {
    // The migration in the middle needs 4 s, the `io_timeout` is 1 s: longer than three of them, so only its working
    // session, never a new row, is its progress. The others are quick.
    slow_migrations(&pool, "0", middle()?, "4").await?;
    let started = tokio::time::timeout(
        START_BOUND,
        connect(
            &config(1)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )
    .await?;
    let gateway = started.map_err(|error| {
        format!("the gateway exited during one long migration that was working: {error:?}")
    })?;
    gateway.close().await;
    assert_eq!(applied(&pool).await?, all()?);
    Ok(())
}

/// Passes bytes both ways until `frozen`; from then on what arrives is never passed on and the sockets stay open: a
/// database that answers nothing.
async fn freezing_proxy(
    upstream: SocketAddr,
) -> Result<(SocketAddr, Arc<AtomicBool>), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let address = listener.local_addr()?;
    let frozen = Arc::new(AtomicBool::new(false));
    let shared = Arc::clone(&frozen);
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(relay(client, upstream, Arc::clone(&shared)));
        }
    });
    Ok((address, frozen))
}

/// One client's connection, to the database and back, until `frozen`.
async fn relay(client: TcpStream, upstream: SocketAddr, frozen: Arc<AtomicBool>) {
    let Ok(server) = TcpStream::connect(upstream).await else {
        return;
    };
    let (from_client, to_client) = client.into_split();
    let (from_server, to_server) = server.into_split();
    tokio::join!(
        pass(from_client, to_server, Arc::clone(&frozen)),
        pass(from_server, to_client, frozen),
    );
}

async fn pass(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, frozen: Arc<AtomicBool>) {
    let mut buffer = vec![0_u8; 16 * 1024];
    loop {
        let Ok(read) = from.read(&mut buffer).await else {
            return;
        };
        if read == 0 {
            return;
        }
        if frozen.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if to
            .write_all(buffer.get(..read).unwrap_or_default())
            .await
            .is_err()
        {
            return;
        }
    }
}

/// The start ended, within a bound, naming the migrations' step as GW-U-060 asks.
fn named_migrations(started: Result<PgPool, GatewayError>) -> TestResult {
    let Err(error) = started else {
        return Err("the gateway started on a database that answers nothing".into());
    };
    assert!(
        matches!(error, GatewayError::StartupTimeout("database migrations")),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "start-up step 'database migrations' timed out"
    );
    Ok(())
}

// TEST: GW-I-507
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_507_a_database_that_stops_answering_during_the_migrations_ends_the_start_by_name(
    pool: PgPool,
) -> TestResult {
    slow_migrations(&pool, "0.05", -1, "0").await?;
    let (proxy, frozen) = freezing_proxy(upstream().await?).await?;
    let secrets = secrets(&pool, Some(proxy))?;
    let config = config(1)?;
    let cancel = CancellationToken::new();
    let start = connect(&config, &secrets, &cancel);
    let freeze = async {
        until_applied(&pool, 3).await?;
        frozen.store(true, Ordering::SeqCst);
        Ok::<(), Box<dyn std::error::Error>>(())
    };
    let (started, froze) = tokio::join!(tokio::time::timeout(START_BOUND, start), freeze);
    froze?;
    named_migrations(started?)
}

// TEST: GW-I-507
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_507_a_lock_that_its_holder_never_gives_back_ends_the_start_by_name(
    pool: PgPool,
) -> TestResult {
    // Another session takes sqlx's table and then does nothing: the migrations' first read of it waits for ever.
    slow_migrations(&pool, "0", -1, "0").await?;
    let mut holder = PgConnection::connect_with(&pool.connect_options()).await?;
    sqlx::raw_sql("BEGIN; LOCK TABLE _sqlx_migrations IN ACCESS EXCLUSIVE MODE")
        .execute(&mut holder)
        .await?;
    let started = tokio::time::timeout(
        START_BOUND,
        connect(
            &config(1)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )
    .await?;
    sqlx::raw_sql("ROLLBACK").execute(&mut holder).await?;
    holder.close().await?;
    named_migrations(started)
}

/// sqlx's key for the migrations' advisory lock on `database` (sqlx-postgres 0.9.0, `generate_lock_id`): CRC-32
/// (ISO-HDLC) of the name, times 0x3d32ad9e.
fn sqlx_lock_id(database: &str) -> i64 {
    let mut crc: u32 = 0xffff_ffff;
    for byte in database.bytes() {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    0x3d32_ad9e * i64::from(!crc)
}

// TEST: GW-I-508
#[test]
fn gw_i_508_the_lock_key_is_sqlx_own() {
    // CRC-32 (ISO-HDLC) of "123456789" is 0xcbf43926, the algorithm's check value.
    assert_eq!(sqlx_lock_id("123456789"), 0x3d32_ad9e * 0xcbf4_3926_i64);
}

// TEST: GW-I-508
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_508_another_gateway_migrating_for_longer_than_io_timeout_is_waited_for(
    pool: PgPool,
) -> TestResult {
    // A migrates, 0.1 s a migration, with time enough; B starts once A is part-way, with an `io_timeout` of 1 s, and
    // waits for A's lock while A's rows grow.
    slow_migrations(&pool, "0.1", -1, "0").await?;
    let (first_config, first_secrets) = (config(120)?, secrets(&pool, None)?);
    let first_cancel = CancellationToken::new();
    let first = connect(&first_config, &first_secrets, &first_cancel);
    let second = async {
        until_applied(&pool, 3).await?;
        let began = Instant::now();
        let started = tokio::time::timeout(
            START_BOUND,
            connect(
                &config(1)?,
                &secrets(&pool, None)?,
                &CancellationToken::new(),
            ),
        )
        .await
        .map_err(|_| "B never ended".to_owned())?;
        Ok::<_, Box<dyn std::error::Error>>((started, began.elapsed()))
    };
    let (first, second) = tokio::join!(tokio::time::timeout(START_BOUND, first), second);
    first?
        .map_err(|error| format!("A, the gateway that migrates, exited: {error:?}"))?
        .close()
        .await;
    let (second, waited) = second?;
    second
        .map_err(|error| {
            format!("B exited after {waited:?} while A's migrations made progress: {error:?}")
        })?
        .close()
        .await;
    assert!(
        waited > Duration::from_secs(1),
        "B waited longer than its io_timeout, else this case proves nothing: {waited:?}"
    );
    assert_eq!(applied(&pool).await?, all()?);
    let failed: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE NOT success")
        .fetch_one(&pool)
        .await?;
    assert_eq!(failed, 0);
    Ok(())
}

// TEST: GW-I-508
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_508_another_gateway_in_one_long_migration_is_waited_for(pool: PgPool) -> TestResult {
    // A runs one migration of 4 s, longer than three of B's `io_timeout`s: no row is added meanwhile, and B's own
    // session waits for A's lock. B's progress is that A's session is at work.
    slow_migrations(&pool, "0", middle()?, "4").await?;
    let first_cancel = CancellationToken::new();
    let (first_config, first_secrets) = (config(120)?, secrets(&pool, None)?);
    let first = connect(&first_config, &first_secrets, &first_cancel);
    let before_middle = i64::try_from(MIGRATOR.migrations.len() / 2)?;
    let second = async {
        until_applied(&pool, before_middle).await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let began = Instant::now();
        let started = tokio::time::timeout(
            START_BOUND,
            connect(
                &config(1)?,
                &secrets(&pool, None)?,
                &CancellationToken::new(),
            ),
        )
        .await
        .map_err(|_| "B never ended".to_owned())?;
        Ok::<_, Box<dyn std::error::Error>>((started, began.elapsed()))
    };
    let (first, second) = tokio::join!(tokio::time::timeout(START_BOUND, first), second);
    first?
        .map_err(|error| format!("A, the gateway that migrates, exited: {error:?}"))?
        .close()
        .await;
    let (second, waited) = second?;
    second
        .map_err(|error| {
            format!("B exited after {waited:?} while A's one long migration worked: {error:?}")
        })?
        .close()
        .await;
    assert!(
        waited > Duration::from_secs(3),
        "B waited longer than three io_timeouts, else this case proves nothing: {waited:?}"
    );
    assert_eq!(applied(&pool).await?, all()?);
    Ok(())
}

// TEST: GW-I-511
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_511_the_fill_after_the_migrations_keeps_its_statement_bound(
    pool: PgPool,
) -> TestResult {
    // The migrations are done; another session holds `workspaces` and does nothing, so the fill's UPDATE waits. The
    // start ends at its I/O bound, and the server ends that UPDATE with it: no gateway session is left waiting.
    connect(
        &config(10)?,
        &secrets(&pool, None)?,
        &CancellationToken::new(),
    )
    .await?
    .close()
    .await;
    let mut holder = PgConnection::connect_with(&pool.connect_options()).await?;
    sqlx::raw_sql("BEGIN; LOCK TABLE workspaces IN EXCLUSIVE MODE")
        .execute(&mut holder)
        .await?;
    let started = tokio::time::timeout(
        START_BOUND,
        connect(
            &config(1)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )
    .await?;
    assert!(
        started.is_err(),
        "the fill waited for a held table, so the start can't succeed"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity
         WHERE application_name = 'tqa-gateway' AND wait_event_type = 'Lock' AND datname = current_database()",
    )
    .fetch_one(&pool)
    .await?;
    sqlx::raw_sql("ROLLBACK").execute(&mut holder).await?;
    holder.close().await?;
    assert_eq!(waiting, 0, "the cut start's fill still waits for the table");
    Ok(())
}

// TEST: GW-I-508
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_508_a_holder_of_the_migrations_lock_that_makes_no_progress_ends_the_start_by_name(
    pool: PgPool,
) -> TestResult {
    slow_migrations(&pool, "0", -1, "0").await?;
    let options = pool.connect_options();
    let database = options
        .get_database()
        .ok_or("the test's database has a name")?;
    let mut holder = PgConnection::connect_with(&options).await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(sqlx_lock_id(database))
        .execute(&mut holder)
        .await?;
    let started = tokio::time::timeout(
        START_BOUND,
        connect(
            &config(1)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )
    .await?;
    holder.close().await?;
    assert_eq!(
        applied(&pool).await?,
        0,
        "nothing migrated past the held lock"
    );
    named_migrations(started)
}

// TEST: GW-I-509
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_509_a_start_cut_off_during_a_long_statement_stops_it(pool: PgPool) -> TestResult {
    // The middle migration needs 30 s. The first start is cut off while it runs: as when the process is stopped,
    // its future and its connection are dropped.
    let middle = middle()?;
    let before = i64::try_from(
        MIGRATOR
            .migrations
            .iter()
            .take_while(|migration| migration.version != middle)
            .count(),
    )?;
    slow_migrations(&pool, "0", middle, "30").await?;
    let cancel = CancellationToken::new();
    let cut = cancel.clone();
    let watched = pool.clone();
    let watcher = tokio::spawn(async move {
        let result = until_applied(&watched, before).await;
        // Into the long statement: the migrations before it are done, its row's trigger sleeps.
        tokio::time::sleep(Duration::from_millis(500)).await;
        cut.cancel();
        result
    });
    let first = tokio::time::timeout(
        START_BOUND,
        connect(&config(120)?, &secrets(&pool, None)?, &cancel),
    )
    .await?;
    watcher.await??;
    assert!(matches!(first, Err(GatewayError::Cancelled)), "{first:?}");
    // The disk is quick again. The trigger's function is replaced, not dropped: a DROP TRIGGER would wait for the
    // table lock of the very statement this case is about.
    sqlx::raw_sql(
        "CREATE OR REPLACE FUNCTION test_slow_migration() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN RETURN NEW; END $$",
    )
    .execute(&pool)
    .await?;
    let began = Instant::now();
    let second = tokio::time::timeout(
        START_BOUND,
        connect(
            &config(10)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )
    .await?;
    let took = began.elapsed();
    second
        .map_err(|error| format!("the start after a cut-off one exited after {took:?}: {error:?}"))?
        .close()
        .await;
    // Without the stop, the next start waits for the old statement's 30 s, which holds sqlx's lock.
    assert!(
        took < Duration::from_secs(10),
        "the next start waited for the cut-off statement: {took:?}"
    );
    assert_eq!(applied(&pool).await?, all()?);
    Ok(())
}

/// The JSON log of everything `future` logs, as the gateway writes it.
async fn log_of<T>(
    future: impl std::future::Future<Output = T>,
) -> Result<(T, String), Box<dyn std::error::Error>> {
    #[derive(Clone, Default)]
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .map_err(|_| std::io::Error::other("capture lock"))?
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    let result = future.await;
    drop(guard);
    let text = String::from_utf8(capture.0.lock().map_err(|_| "capture lock")?.clone())?;
    Ok((result, text))
}

/// The ERROR line that names the failed migration, as a JSON object's fields.
fn failed_migration(log: &str) -> Option<serde_json::Value> {
    log.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|entry| {
            entry["level"] == "ERROR" && entry["fields"]["message"] == "a database migration failed"
        })
        .map(|entry| entry["fields"].clone())
}

/// An event trigger that runs `body` at every DDL statement once `after` migrations are recorded: a failure inside a
/// migration's own SQL, which sqlx names by the migration's version.
async fn on_ddl_after(pool: &PgPool, after: i64, body: &str) -> TestResult {
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION test_on_ddl() RETURNS event_trigger LANGUAGE plpgsql AS $$
         BEGIN
             IF (SELECT count(*) FROM _sqlx_migrations) >= {after} THEN
                 {body}
             END IF;
         END $$;
         CREATE EVENT TRIGGER test_on_ddl ON ddl_command_start EXECUTE FUNCTION test_on_ddl();"
    )))
    .execute(pool)
    .await?;
    Ok(())
}

/// The migration that runs next: the first one sqlx hasn't recorded.
async fn next_migration(pool: &PgPool) -> Result<i64, Box<dyn std::error::Error>> {
    let done = usize::try_from(applied(pool).await?)?;
    Ok(MIGRATOR
        .migrations
        .get(done)
        .ok_or("a migration is left")?
        .version)
}

// TEST: GW-I-513
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_513_a_migration_that_fails_names_its_version_and_sqlstate(
    pool: PgPool,
) -> TestResult {
    // A migration past the middle fails as on a full disk, in its own SQL; the server's message carries a made-up
    // value that is never logged.
    slow_migrations(&pool, "0", -1, "0").await?;
    let half = all()? / 2;
    on_ddl_after(
        &pool,
        half,
        "RAISE EXCEPTION 'could not extend file for value f62-made-up-7' USING ERRCODE = 'disk_full';",
    )
    .await?;
    let (started, log) = log_of(Box::pin(connect(
        &config(10)?,
        &secrets(&pool, None)?,
        &CancellationToken::new(),
    )))
    .await?;
    assert!(
        started.is_err(),
        "the migration failed, so the start can't succeed"
    );
    let fields =
        failed_migration(&log).ok_or_else(|| format!("no line names the migration: {log}"))?;
    assert_eq!(fields["version"], next_migration(&pool).await?, "{fields}");
    assert_eq!(fields["sqlstate"], "53100", "{fields}");
    assert_eq!(fields["condition"], "disk_full", "{fields}");
    assert_eq!(fields["reason"], "the database refused it", "{fields}");
    assert!(
        !log.contains("f62-made-up-7"),
        "the server's message was logged"
    );

    // The same state in sqlx's own record of the next migration: sqlx gives no version there, so none is logged.
    let next = next_migration(&pool).await?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP EVENT TRIGGER test_on_ddl;
         CREATE FUNCTION test_full_disk() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             IF NEW.version = {next} THEN
                 RAISE EXCEPTION 'could not extend file for value f62-made-up-8' USING ERRCODE = 'disk_full';
             END IF;
             RETURN NEW;
         END $$;
         CREATE TRIGGER test_full_disk BEFORE INSERT ON _sqlx_migrations
             FOR EACH ROW EXECUTE FUNCTION test_full_disk();"
    )))
    .execute(&pool)
    .await?;
    let (started, log) = log_of(Box::pin(connect(
        &config(10)?,
        &secrets(&pool, None)?,
        &CancellationToken::new(),
    )))
    .await?;
    assert!(
        started.is_err(),
        "sqlx's record failed, so the start can't succeed"
    );
    let fields =
        failed_migration(&log).ok_or_else(|| format!("no line names the record: {log}"))?;
    assert!(fields.get("version").is_none(), "{fields}");
    assert_eq!(fields["sqlstate"], "53100", "{fields}");
    assert_eq!(fields["condition"], "disk_full", "{fields}");
    assert!(
        !log.contains("f62-made-up-8"),
        "the server's message was logged"
    );
    Ok(())
}

// TEST: GW-I-513
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_513_a_migration_left_unfinished_or_changed_is_named(pool: PgPool) -> TestResult {
    // sqlx's record says the first migration failed part-way (Dirty); then, with that row fixed, that it was applied
    // with another checksum (VersionMismatch).
    let first = MIGRATOR.migrations.first().ok_or("there are migrations")?;
    slow_migrations(&pool, "0", -1, "0").await?;
    for (success, checksum, reason) in [
        (
            false,
            first.checksum.to_vec(),
            "an earlier start left it unfinished",
        ),
        (true, vec![0_u8; 48], "it changed after it was applied"),
    ] {
        sqlx::query("DELETE FROM _sqlx_migrations")
            .execute(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
             VALUES ($1, $2, $3, $4, 0)",
        )
        .bind(first.version)
        .bind(first.description.as_ref())
        .bind(success)
        .bind(checksum)
        .execute(&pool)
        .await?;
        let (started, log) = log_of(Box::pin(connect(
            &config(10)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        )))
        .await?;
        assert!(started.is_err(), "{reason}: the start can't succeed");
        let fields = failed_migration(&log)
            .ok_or_else(|| format!("{reason}: no line names the migration: {log}"))?;
        assert_eq!(fields["version"], first.version, "{fields}");
        assert_eq!(fields["reason"], reason, "{fields}");
    }
    Ok(())
}

// TEST: GW-I-513
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_513_a_database_a_newer_release_made_is_named(pool: PgPool) -> TestResult {
    // Back to an older release without restoring the database: sqlx's record holds a migration this program doesn't
    // know.
    let newer = MIGRATOR
        .migrations
        .last()
        .ok_or("there are migrations")?
        .version
        + 1;
    slow_migrations(&pool, "0", -1, "0").await?;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES ($1, 'a newer release', true, '\\x00', 0)",
    )
    .bind(newer)
    .execute(&pool)
    .await?;
    let (started, log) = log_of(Box::pin(connect(
        &config(10)?,
        &secrets(&pool, None)?,
        &CancellationToken::new(),
    )))
    .await?;
    assert!(
        started.is_err(),
        "a newer release's database can't start this one"
    );
    let fields =
        failed_migration(&log).ok_or_else(|| format!("no line names the migration: {log}"))?;
    assert_eq!(fields["version"], newer, "{fields}");
    assert_eq!(fields["reason"], "a newer release made it", "{fields}");
    Ok(())
}

// TEST: GW-I-513
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_513_a_connection_ended_during_a_migration_is_named(pool: PgPool) -> TestResult {
    // The server ends the migrating session inside a migration past the middle (as at a shutdown or a crash).
    slow_migrations(&pool, "0", -1, "0").await?;
    on_ddl_after(&pool, all()? / 2, "PERFORM pg_sleep(30);").await?;
    let watched = pool.clone();
    let ender = tokio::spawn(async move {
        let began = Instant::now();
        loop {
            let ended: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM (SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                 WHERE wait_event = 'PgSleep' AND datname = current_database()
                 AND pid <> pg_backend_pid()) AS ended",
            )
            .fetch_one(&watched)
            .await
            .map_err(|error| error.to_string())?;
            if ended > 0 {
                return Ok::<(), String>(());
            }
            if began.elapsed() > Duration::from_secs(60) {
                return Err("the middle migration never ran".to_owned());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    let (started, log) = log_of(Box::pin(connect(
        &config(10)?,
        &secrets(&pool, None)?,
        &CancellationToken::new(),
    )))
    .await?;
    ender.await??;
    assert!(started.is_err(), "the migration's connection ended");
    let fields =
        failed_migration(&log).ok_or_else(|| format!("no line names the migration: {log}"))?;
    assert_eq!(fields["version"], next_migration(&pool).await?, "{fields}");
    assert_eq!(fields["sqlstate"], "57P01", "{fields}");
    assert_eq!(fields["condition"], "admin_shutdown", "{fields}");
    assert_eq!(
        fields["reason"], "the connection to the database ended",
        "{fields}"
    );
    Ok(())
}

// TEST: GW-I-513
#[tokio::test]
async fn gw_i_513_every_way_out_of_the_migrator_logs_one_error_line() -> TestResult {
    use sqlx::migrate::MigrateError;
    fn io() -> sqlx::Error {
        sqlx::Error::Io(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "made-up-io-text",
        ))
    }
    let ended = "the connection to the database ended";
    let unmatched = "the database's record doesn't match this release";
    let refused = "sqlx refused the migrations";
    let cases: Vec<(MigrateError, Option<i64>, &str)> = vec![
        (MigrateError::Execute(io()), None, ended),
        (MigrateError::ExecuteMigration(io(), 7), Some(7), ended),
        (
            MigrateError::ExecuteMigration(
                sqlx::Error::Protocol("made-up-protocol-text".into()),
                7,
            ),
            Some(7),
            "the migration failed",
        ),
        (
            MigrateError::Source("made-up-source-text".into()),
            None,
            "this release's migrations couldn't be read",
        ),
        (
            MigrateError::VersionMissing(7),
            Some(7),
            "a newer release made it",
        ),
        (
            MigrateError::VersionMismatch(7),
            Some(7),
            "it changed after it was applied",
        ),
        (
            MigrateError::Dirty(7),
            Some(7),
            "an earlier start left it unfinished",
        ),
        (MigrateError::VersionNotPresent(7), Some(7), unmatched),
        (MigrateError::VersionTooOld(7, 8), Some(7), unmatched),
        (MigrateError::VersionTooNew(7, 8), Some(7), unmatched),
        (MigrateError::ForceNotSupported, None, refused),
        (
            MigrateError::CreateSchemasNotSupported("made-up-schema-text".into()),
            None,
            refused,
        ),
        (MigrateError::SkipNotSupported(), None, refused),
    ];
    for (error, version, reason) in cases {
        let shown = format!("{error:?}");
        let (mapped, log) = log_of(async { super::migration_failed(&error) }).await?;
        assert!(
            matches!(mapped, GatewayError::StoreUnavailable),
            "{shown}: {mapped:?}"
        );
        let lines = log
            .lines()
            .filter(|line| line.contains(r#""level":"ERROR""#))
            .count();
        assert_eq!(lines, 1, "{shown}: {log}");
        let fields = failed_migration(&log).ok_or_else(|| format!("{shown}: no line: {log}"))?;
        assert_eq!(fields["reason"], reason, "{shown}");
        match version {
            Some(version) => assert_eq!(fields["version"], version, "{shown}"),
            None => assert!(fields.get("version").is_none(), "{shown}: {fields}"),
        }
        assert!(
            !log.contains("made-up"),
            "{shown}: the error's own text was logged: {log}"
        );
    }
    Ok(())
}
