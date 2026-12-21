//! GW-U-282: plain `/readyz`'s database check answers within its 1 s connect bound when the database can't be reached
//! (the database-stops design, D7): monitors and the installer poll it, and the pool's 5 s stacked up.
use super::{CONNECT_BOUND, reachable};
use crate::GatewayError;
use sqlx::postgres::PgConnectOptions;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

fn options(port: u16) -> PgConnectOptions {
    PgConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("tqa")
        .database("tqa")
}

// TEST: GW-U-282
#[tokio::test]
async fn gw_u_282_plain_readyz_answers_within_its_connect_bound()
-> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(CONNECT_BOUND, Duration::from_secs(1));
    let bound = tqa_testkit::deadline::scaled(Duration::from_millis(1500));
    // A server that takes the connection and never answers, as a database host that hangs does.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = silent.local_addr()?.port();
    let held = tokio::spawn(async move {
        let mut kept = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            kept.push(socket);
        }
    });
    let asked = Instant::now();
    let answer = reachable(
        &options(port),
        Duration::from_secs(5),
        &CancellationToken::new(),
    )
    .await;
    let took = asked.elapsed();
    held.abort();
    assert!(
        matches!(answer, Err(GatewayError::StoreUnavailable)),
        "{answer:?}"
    );
    assert!(
        took < bound,
        "a silent server held plain /readyz for {took:?}"
    );
    // Nobody listening, as when the database's container is gone.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = closed.local_addr()?.port();
    drop(closed);
    let asked = Instant::now();
    let answer = reachable(
        &options(port),
        Duration::from_secs(5),
        &CancellationToken::new(),
    )
    .await;
    let took = asked.elapsed();
    assert!(
        matches!(answer, Err(GatewayError::StoreUnavailable)),
        "{answer:?}"
    );
    assert!(
        took < bound,
        "a closed port held plain /readyz for {took:?}"
    );
    Ok(())
}
