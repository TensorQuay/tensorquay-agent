//! GW-I-650: the pass that gives out places runs every second and on every change, so what it costs may not grow with the line. It
//! asked two statements about the workspace of each waiting task, 600 of 614 with 300 waiting (found on 27 Dec 2026).
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/log_capture.rs"]
mod log_capture;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::Agent;
use reqwest::Method;
use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tracing::instrument::WithSubscriber;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The statements that one pass sends. A statement's place in the code is logged from its second time on, so the caller lets
/// one pass go by first.
async fn one_pass(f: &Fixture) -> Result<Vec<String>> {
    let capture = log_capture::Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(capture.clone())
        .finish();
    f.gateway
        .sandboxes()
        .admission_pass_now()
        .with_subscriber(subscriber)
        .await?;
    Ok(capture
        .text()?
        .lines()
        .filter(|line| line.contains("sqlx::query"))
        .map(str::to_owned)
        .collect())
}

// TEST: GW-I-650
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_650_a_longer_line_costs_no_more_statements(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[admission]\nslots=1",
        async |f| {
            f.admin().await?;
            let (user, cookie) = f.member("kim@example.invalid").await?;
            let mut sent = Vec::new();
            // The first one takes the only place; the others wait, each on a workspace of its own.
            for (number, count) in [(0, 1), (1, 3), (2, 12)] {
                for task in 0..count {
                    let agent = Agent::new(f, user.id, &format!("Task {number}.{task}")).await?;
                    let path = format!("/api/v1/conversations/{}/messages", agent.id);
                    let key = format!("m-{number}-{task}");
                    let body = Some(json!({"text": "Go."}));
                    let (status, answer) =
                        call(f, Method::POST, &path, &cookie, (body, Some(&key))).await?;
                    assert_eq!(status, 202, "{answer}");
                }
                one_pass(f).await?;
                sent.push(one_pass(f).await?);
            }
            assert!(
                sent[0].len() > 4,
                "control: the log has the pass's statements"
            );
            let counts: Vec<usize> = sent.iter().map(Vec::len).collect();
            assert_eq!(counts[1], counts[2], "3 waiting, then 15: {counts:?}");
            Ok(())
        },
    ))
    .await
}
