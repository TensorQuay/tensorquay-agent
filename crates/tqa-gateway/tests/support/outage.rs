//! The test's own database made unreachable while an operation runs, then allowed again (GW-E-020, GW-I-545, GW-I-546).
use crate::support::{self, Fixture, TestResult};
use futures::FutureExt;
use sqlx::postgres::PgPoolOptions;
use std::panic::AssertUnwindSafe;

/// Runs `operation` while no session can reach the test's database: new connections refused, its sessions ended.
pub async fn unavailable(f: &Fixture, operation: impl Future<Output = TestResult>) -> TestResult {
    let name = f
        .pool
        .connect_options()
        .get_database()
        .ok_or("database name")?
        .to_owned();
    assert!(
        name.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    );
    let admin = tokio::time::timeout(
        support::liveness(),
        PgPoolOptions::new()
            .max_connections(1)
            .connect_with((*f.pool.connect_options()).clone().database("postgres")),
    )
    .await??;
    let outcome = AssertUnwindSafe(async {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "ALTER DATABASE \"{name}\" ALLOW_CONNECTIONS false"
        )))
        .execute(&admin)
        .await?;
        sqlx::query("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname=$1")
            .bind(&name)
            .execute(&admin)
            .await?;
        operation.await
    })
    .catch_unwind()
    .await;
    let restore = sqlx::query(sqlx::AssertSqlSafe(format!(
        "ALTER DATABASE \"{name}\" ALLOW_CONNECTIONS true"
    )))
    .execute(&admin)
    .await;
    admin.close().await;
    restore?;
    match outcome {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}
