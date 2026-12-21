//! GW-I-547: while the database is gone, a sweep says so once, not every 5 s, and once when it works again (the
//! database-stops design, D8; it logged "channel decision sweep failed" every 5 s, about 17,000 lines a day).
#[path = "support/log_capture.rs"]
mod log_capture;
#[path = "support/outage.rs"]
mod outage;
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::time::Duration;
use support::TestResult;

/// The process's subscriber at the gateway's own default filter, so it also sees spawned tasks.
fn capture_logs() -> Result<log_capture::Capture, Box<dyn std::error::Error>> {
    static CAPTURE: std::sync::OnceLock<Option<log_capture::Capture>> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = log_capture::Capture::default();
            let filter = tqa_gateway::logging::filter(None).ok()?;
            let subscriber = tracing_subscriber::fmt()
                .with_writer(capture.clone())
                .with_ansi(false)
                .with_env_filter(filter)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .ok()
                .map(|()| capture)
        })
        .clone()
        .ok_or_else(|| "another global tracing subscriber was already set".into())
}

/// The lines about the channel decision sweep, which runs every 5 s.
fn sweep_lines(capture: &log_capture::Capture) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    Ok(capture
        .text()?
        .lines()
        .filter(|line| line.contains("channel decision sweep"))
        .map(str::to_owned)
        .collect())
}

// TEST: GW-I-547
#[sqlx::test]
#[ignore = "requires TQA_DATABASE_URL and DATABASE_URL"]
async fn gw_i_547_a_sweep_without_its_database_says_so_once_and_once_when_back(
    pool: PgPool,
) -> TestResult {
    let capture = capture_logs()?;
    support::run(pool, async |f| {
        // Three sweeps or more without the database.
        outage::unavailable(f, async {
            tokio::time::sleep(Duration::from_secs(16)).await;
            Ok(())
        })
        .await?;
        let gone = sweep_lines(&capture)?;
        assert_eq!(gone.len(), 1, "once, not per sweep: {gone:?}");
        assert!(
            gone[0].contains("WARN") && gone[0].contains("can't be reached"),
            "{gone:?}"
        );
        // The next sweep works again and says so once.
        let until = tokio::time::Instant::now() + tqa_testkit::deadline::scaled(support::DEADLINE);
        while sweep_lines(&capture)?.len() < 2 && tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let lines = sweep_lines(&capture)?;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("works again"), "{lines:?}");
        Ok(())
    })
    .await
}
