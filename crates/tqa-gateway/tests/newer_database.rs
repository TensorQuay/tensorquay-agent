//! GW-I-485: an earlier release started on a database that a newer one has opened says so. Migrations only go forward,
//! so it can't start there; the log line and the command's last line name the first migration it doesn't know and the
//! two ways on, never a statement or the database's address.
#[path = "support/log_capture.rs"]
mod log_capture;

use secrecy::SecretString;
use sqlx::{ConnectOptions, PgPool};
use tokio_util::sync::CancellationToken;
use tqa_gateway::{Gateway, GatewayConfig, GatewayError, GatewaySecrets, MIGRATOR};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// What the gateway says of a database it can't use, when all it knows is that.
const PLAIN: &str = "event or account store is unavailable";

const MODELS: &str = "[[routes]]\nname='local'\nprotocol='openai_chat'\nbase_url='http://127.0.0.1:9'\n\
                      model='unused'\nauth={kind='bearer'}\nkey_ref='secrets/local'\n";

/// The process's one subscriber, at the gateway's own default filter.
fn capture_logs() -> TestResult<log_capture::Capture> {
    let capture = log_capture::Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(capture.clone())
        .with_ansi(false)
        .with_env_filter(tqa_gateway::logging::filter(None)?)
        .finish();
    tracing::subscriber::set_global_default(subscriber)?;
    Ok(capture)
}

/// Starts the gateway as its command does, on the database of `pool`; the error it ends with.
async fn refused(pool: &PgPool, directory: &std::path::Path) -> TestResult<GatewayError> {
    let models = directory.join("models.toml");
    std::fs::write(&models, MODELS)?;
    let image = format!("sha256:{}", "a".repeat(64));
    let config = GatewayConfig::from_toml(&format!(
        "listen='127.0.0.1:0'\npublic_origin='http://localhost:8080'\nmodels_path='{}'\n\
         [storage]\nroot='{}'\n[runtime]\nbackend='docker'\nimage='{image}'\n",
        models.display(),
        directory.display()
    ))?;
    let url: String = pool.connect_options().to_url_lossy().into();
    let secrets = GatewaySecrets::new(SecretString::from(url), None)?;
    match Gateway::connect(config, secrets, CancellationToken::new()).await {
        Ok(_) => Err("the gateway started on a database with a migration it doesn't know".into()),
        Err(error) => Ok(error),
    }
}

/// A migration this build doesn't have, recorded as applied.
async fn applied(pool: &PgPool, version: i64) -> TestResult {
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES ($1, 'of another release', true, '\\x00', 0)",
    )
    .bind(version)
    .execute(pool)
    .await?;
    Ok(())
}

async fn recorded(pool: &PgPool) -> TestResult<Vec<i64>> {
    Ok(
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await?,
    )
}

// TEST: GW-I-485
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_485_a_database_of_a_newer_release_is_named_at_start_up(pool: PgPool) -> TestResult {
    let logs = capture_logs()?;
    let directory = tempfile::tempdir()?;
    let known = MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .max()
        .ok_or("no embedded migration")?;

    // A migration missing below the newest one known isn't a newer release's: nothing sends the reader to one.
    applied(&pool, 0).await?;
    let error = refused(&pool, directory.path()).await?;
    assert_eq!(error.to_string(), PLAIN);
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 0")
        .execute(&pool)
        .await?;

    // A newer release added two.
    applied(&pool, known + 1).await?;
    applied(&pool, known + 2).await?;
    let before = recorded(&pool).await?;
    let earlier = logs.text()?.len();
    let error = refused(&pool, directory.path()).await?;
    let said = error.to_string();
    let logged = logs.text()?.split_off(earlier);
    let line = logged
        .lines()
        .find(|line| line.contains("a start-up step failed"))
        .ok_or_else(|| format!("no failed step in the log: {logged}"))?;
    assert!(
        line.contains("ERROR") && line.contains("database migrations"),
        "{line}"
    );
    // The same words where a person looks: the log, and the line the command ends with.
    for (place, text) in [("log", line), ("command", said.as_str())] {
        for expected in [
            "newer release".to_owned(),
            format!("migration {}", known + 1),
            "start the newer release".to_owned(),
            "restore the backup".to_owned(),
        ] {
            assert!(text.contains(&expected), "{place}: no {expected:?}: {text}");
        }
    }
    // No statement and no address, in any line of this start.
    let options = pool.connect_options();
    let address = format!("{}:{}", options.get_host(), options.get_port());
    let database = options.get_database().ok_or("no database name")?;
    for hidden in [
        "_sqlx_migrations",
        "SELECT",
        "postgres://",
        address.as_str(),
        database,
    ] {
        assert!(!logged.contains(hidden), "the log holds {hidden:?}");
        assert!(!said.contains(hidden), "the command says {hidden:?}");
    }
    // Nothing was changed: the newer release starts on it again.
    assert_eq!(recorded(&pool).await?, before);
    Ok(())
}
