//! GW-I-513: every way a start-up migration run fails is logged at ERROR, with the migration's version when sqlx
//! gives one, the SQLSTATE and its condition name, and a reason of fixed words; never the error's own text.
use super::{
    CancellationToken, GatewayError, MIGRATOR, PgPool, TestResult, all, applied, config, connect,
    secrets, slow_migrations,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// The JSON log of everything `future` logs, as the gateway writes it.
pub(super) async fn log_of<T>(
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
        matches!(started, Err(GatewayError::NewerDatabase { applied, .. }) if applied == newer),
        "a newer release's database can't start this one, and says so: {:?}",
        started.map(|_| "started")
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
async fn gw_i_513_a_missing_migration_below_the_newest_is_a_record_that_doesnt_match(
    pool: PgPool,
) -> TestResult {
    // sqlx's record holds a migration below this release's newest that the release doesn't have: not a newer
    // release's, so nothing sends the person to one (GW-I-485).
    slow_migrations(&pool, "0", -1, "0").await?;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES (0, 'not this release''s', true, '\\x00', 0)",
    )
    .execute(&pool)
    .await?;
    let (started, log) = log_of(Box::pin(connect(
        &config(10)?,
        &secrets(&pool, None)?,
        &CancellationToken::new(),
    )))
    .await?;
    assert!(
        matches!(started, Err(GatewayError::StoreUnavailable)),
        "{:?}",
        started.map(|_| "started")
    );
    let fields =
        failed_migration(&log).ok_or_else(|| format!("no line names the migration: {log}"))?;
    assert_eq!(fields["version"], 0, "{fields}");
    assert_eq!(
        fields["reason"], "the database's record doesn't match this release",
        "{fields}"
    );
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
            if began.elapsed() > Duration::from_mins(1) {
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
async fn gw_i_513_a_missing_migration_above_the_newest_is_a_newer_releases() -> TestResult {
    let known = MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .max()
        .ok_or("there are migrations")?;
    let error = sqlx::migrate::MigrateError::VersionMissing(known + 1);
    let (mapped, log) = log_of(async { crate::db::migration_failed(&error) }).await?;
    assert!(
        matches!(mapped, GatewayError::NewerDatabase { applied, known: said } if applied == known + 1 && said == known),
        "{mapped:?}"
    );
    let lines = log
        .lines()
        .filter(|line| line.contains(r#""level":"ERROR""#))
        .count();
    assert_eq!(lines, 1, "{log}");
    let fields = failed_migration(&log).ok_or_else(|| format!("no line: {log}"))?;
    assert_eq!(fields["reason"], "a newer release made it", "{fields}");
    assert_eq!(fields["version"], known + 1, "{fields}");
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
        // Below this release's newest: not a newer release's (GW-I-485).
        (MigrateError::VersionMissing(7), Some(7), unmatched),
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
        let (mapped, log) = log_of(async { crate::db::migration_failed(&error) }).await?;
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
