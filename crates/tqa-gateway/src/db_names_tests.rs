//! GW-I-494: the log names the migration in work, by version and description, while it is still working and when the
//! migrations made no progress; two gateways starting at once on an empty database both start.
use super::{
    CancellationToken, GatewayError, MIGRATOR, PgPool, START_BOUND, TestResult, all, applied,
    config, connect, failures::log_of, middle, secrets, slow_migrations,
};
use sqlx::{Connection, PgConnection};

/// The advisory lock the stuck migration's row waits for.
const KEY: i64 = 494_494;

/// The fields of every JSON log line whose message is `message`, in order.
fn lines_of(log: &str, message: &str) -> Vec<serde_json::Value> {
    log.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|entry| entry["fields"]["message"] == message)
        .map(|entry| entry["fields"].clone())
        .collect()
}

/// The description this release gives the migration `version`.
fn description(version: i64) -> Result<String, Box<dyn std::error::Error>> {
    Ok(MIGRATOR
        .iter()
        .find(|migration| migration.version == version)
        .ok_or("no such migration")?
        .description
        .to_string())
}

/// `fields` name a migration of this release, with its own description.
fn names_a_migration(fields: &serde_json::Value) -> TestResult {
    let version = fields["version"]
        .as_i64()
        .ok_or_else(|| format!("no version: {fields}"))?;
    assert_eq!(
        fields["description"],
        description(version)?.as_str(),
        "{fields}"
    );
    Ok(())
}

// TEST: GW-I-494
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_494_a_long_migration_is_named_while_it_works(pool: PgPool) -> TestResult {
    // As GW-I-506: the middle migration needs 4 s with an `io_timeout` of 1 s, so it is still working for 3 of them.
    let long = middle()?;
    slow_migrations(&pool, "0", long, "4").await?;
    let (started, log) = log_of(Box::pin(tokio::time::timeout(
        START_BOUND,
        connect(
            &config(1)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )))
    .await?;
    started?
        .map_err(|error| {
            format!("the gateway exited during one long migration that was working: {error:?}")
        })?
        .close()
        .await;
    let working = lines_of(&log, "a database migration is still working");
    for fields in &working {
        names_a_migration(fields)?;
    }
    assert!(
        working.iter().any(|fields| fields["version"] == long),
        "no line during the long migration names it: {log}"
    );
    assert_eq!(applied(&pool).await?, all()?);
    Ok(())
}

// TEST: GW-I-494
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_494_migrations_that_made_no_progress_name_the_one_in_work(
    pool: PgPool,
) -> TestResult {
    // The middle migration's row waits for an advisory lock that a session of the test holds and never gives back:
    // a wait for a lock is no progress, and the migration in work is the middle one.
    let stuck = middle()?;
    slow_migrations(&pool, "0", -1, "0").await?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE OR REPLACE FUNCTION test_slow_migration() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            IF NEW.version = {stuck} THEN
                PERFORM pg_advisory_xact_lock({KEY});
            END IF;
            RETURN NEW;
        END $$;"
    )))
    .execute(&pool)
    .await?;
    let mut holder = PgConnection::connect_with(&pool.connect_options()).await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(KEY)
        .execute(&mut holder)
        .await?;
    let (started, log) = log_of(Box::pin(tokio::time::timeout(
        START_BOUND,
        connect(
            &config(1)?,
            &secrets(&pool, None)?,
            &CancellationToken::new(),
        ),
    )))
    .await?;
    holder.close().await?;
    let error = match started? {
        Ok(gateway) => {
            gateway.close().await;
            return Err("the gateway started past a migration that made no progress".into());
        }
        Err(error) => error,
    };
    assert!(
        matches!(error, GatewayError::StartupTimeout("database migrations")),
        "{error:?}"
    );
    let stalled = lines_of(&log, "the database migrations made no progress");
    let fields = stalled
        .first()
        .ok_or_else(|| format!("no line says so: {log}"))?;
    assert_eq!(fields["version"], stuck, "{fields}");
    names_a_migration(fields)?;
    Ok(())
}

// TEST: GW-I-494
#[sqlx::test(migrations = false)]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_494_two_gateways_starting_at_once_on_an_empty_database_both_start(
    pool: PgPool,
) -> TestResult {
    // No sqlx table yet: one gateway takes sqlx's lock, makes the table and migrates; the other waits for the lock and
    // finds them done.
    let (first_config, second_config) = (config(10)?, config(10)?);
    let (first_secrets, second_secrets) = (secrets(&pool, None)?, secrets(&pool, None)?);
    let cancel = CancellationToken::new();
    let (first, second) = tokio::join!(
        Box::pin(tokio::time::timeout(
            START_BOUND,
            connect(&first_config, &first_secrets, &cancel)
        )),
        Box::pin(tokio::time::timeout(
            START_BOUND,
            connect(&second_config, &second_secrets, &cancel)
        )),
    );
    for (which, started) in [("first", first), ("second", second)] {
        started?
            .map_err(|error| format!("the {which} gateway exited: {error:?}"))?
            .close()
            .await;
    }
    assert_eq!(applied(&pool).await?, all()?);
    let failed: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE NOT success")
        .fetch_one(&pool)
        .await?;
    assert_eq!(failed, 0);
    Ok(())
}
