//! GW-I-634: the watchers that run now, as the runtime tells them outside the journal (`watchers.now`, revision 19). A run's
//! events must follow one another without a gap, so a watcher's start and end are journaled only after it; until then the
//! list, Stop watchers and the open pages went by the journal: a stopped watcher stayed listed for the rest of the run,
//! and one begun in it couldn't be stopped at all, though the stop was answered 202.
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How long the runtime is watched for a frame that must not come.
const QUIET: Duration = Duration::from_millis(500);

fn watcher(id: &str) -> Value {
    json!({"id": id, "command": format!("watch {id}"), "started_at": "2026-12-25T21:55:00Z"})
}

fn now(watchers: &[&str]) -> Value {
    let watchers: Vec<Value> = watchers.iter().map(|id| watcher(id)).collect();
    json!({"type": "watchers.now", "watchers": watchers})
}

/// `event` journaled now, by the runtime's clock.
fn journaled(seq: u64, event: Event) -> Result<ServerFrame> {
    Ok(ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        event,
    })
}

fn began(id: &str) -> Event {
    Event::WatcherStarted {
        watcher: id.into(),
        command: format!("watch {id}"),
    }
}

/// The watchers the API lists.
async fn listed(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<Value>> {
    let path = format!("/api/v1/conversations/{id}/watchers");
    let (status, answer) =
        support::call(f, reqwest::Method::GET, &path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{answer}");
    Ok(answer["watchers"].as_array().ok_or("a list")?.clone())
}

/// Waits until exactly the watchers `ids` are listed.
async fn until_listed(f: &Fixture, cookie: &str, id: &ConversationId, ids: &[&str]) -> TestResult {
    let mut last = Vec::new();
    for _ in 0..200 {
        last = listed(f, cookie, id).await?;
        if last.iter().map(|one| &one["id"]).eq(ids.iter()) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err(format!("expected {ids:?}, listed: {last:?}").into())
}

/// Stop watchers under `key`; its status.
async fn stop(f: &Fixture, cookie: &str, id: &ConversationId, key: &str) -> Result<u16> {
    let path = format!("/api/v1/conversations/{id}/watchers/stop");
    let body = (Some(json!({})), Some(key));
    Ok(support::call(f, reqwest::Method::POST, &path, cookie, body)
        .await?
        .0)
}

/// The next `watchers.now` an open page gets: the ids in it.
async fn told(stream: &mut support::stream::Stream) -> Result<Vec<String>> {
    for _ in 0..32 {
        let (sequence, frame) = stream.next().await?;
        let frame = serde_json::to_value(&frame)?;
        if frame["type"] == "watchers.now" {
            assert_eq!(sequence, None, "it is no event of the journal");
            return Ok(frame["watchers"]
                .as_array()
                .ok_or("a list")?
                .iter()
                .filter_map(|one| one["id"].as_str().map(str::to_owned))
                .collect());
        }
    }
    Err("the page wasn't told".into())
}

// TEST: GW-I-634
/// While a run goes: one begun in it is listed and can be stopped, and one that was stopped is listed no more. Nothing of
/// it is stored.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_634_a_start_and_a_stop_during_a_run_are_listed_at_once(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        let mut runtime = f.runtime_for(&id).await?;
        // w1 ran before the run began.
        runtime.send(&journaled(1, began("w1"))?).await?;
        runtime.send(&support::started(2, "r-1")?).await?;
        f.until_sequence(&id, 2).await?;

        runtime.send_json(&now(&["w1", "w2"])).await?;
        until_listed(f, &cookie, &id, &["w1", "w2"]).await?;
        assert_eq!(listed(f, &cookie, &id).await?[1], watcher("w2"));

        runtime.send_json(&now(&["w2"])).await?;
        until_listed(f, &cookie, &id, &["w2"]).await?;
        assert_eq!(stop(f, &cookie, &id, "stop-w2").await?, 202);
        assert!(matches!(
            runtime.action().await?,
            ClientFrame::WatchersStop {}
        ));
        runtime.send_json(&now(&[])).await?;
        until_listed(f, &cookie, &id, &[]).await?;

        // None runs, though the journal still has w1: there is nothing to stop.
        assert_eq!(stop(f, &cookie, &id, "stop-none").await?, 202);
        assert!(runtime.try_action(QUIET).await?.is_none());
        let stored: i64 =
            sqlx::query_scalar("SELECT count(*) FROM events WHERE conversation_id::text = $1")
                .bind(id.as_str())
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(stored, 2);
        Ok(())
    }))
    .await
}

// TEST: GW-I-634
/// Every open page hears of each change, and may ask for the list at once; one that opens in the middle of the run hears
/// how it stands, also when the task never had a watcher before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_634_open_pages_are_told_and_so_is_one_that_opens_later(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        let mut runtime = f.runtime_for(&id).await?;
        runtime.send(&support::started(1, "r-1")?).await?;
        f.until_sequence(&id, 1).await?;

        let mut first = f.stream(&id, &cookie, 0).await?;
        runtime.send_json(&now(&["w1"])).await?;
        assert_eq!(told(&mut first).await?, ["w1"]);
        assert_eq!(listed(f, &cookie, &id).await?, [watcher("w1")]);

        let mut later = f.stream(&id, &cookie, 0).await?;
        assert_eq!(told(&mut later).await?, ["w1"]);

        runtime.send_json(&now(&[])).await?;
        for page in [&mut first, &mut later] {
            assert_eq!(told(page).await?, Vec::<String>::new());
        }
        assert_eq!(listed(f, &cookie, &id).await?, Vec::<Value>::new());
        Ok(())
    }))
    .await
}

// TEST: GW-I-634
/// What a runtime said holds as long as its link: afterwards, and for one that says nothing (an older runtime), the list
/// goes by the journal.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_634_the_list_goes_with_its_link(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        let mut runtime = f.runtime_for(&id).await?;
        runtime.send(&journaled(1, began("w1"))?).await?;
        f.until_sequence(&id, 1).await?;
        until_listed(f, &cookie, &id, &["w1"]).await?;
        runtime.send_json(&now(&["w1", "w2"])).await?;
        until_listed(f, &cookie, &id, &["w1", "w2"]).await?;

        runtime.close().await?;
        f.until_unlinked(&id).await?;
        until_listed(f, &cookie, &id, &["w1"]).await?;

        // The next link says nothing yet, then how it stands.
        let mut runtime = f.runtime_at(&id, 18).await?;
        until_listed(f, &cookie, &id, &["w1"]).await?;
        runtime.close().await?;
        f.until_unlinked(&id).await?;
        let mut runtime = f.runtime_for(&id).await?;
        runtime.send_json(&now(&["w2"])).await?;
        until_listed(f, &cookie, &id, &["w2"]).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-634
/// A sandbox can send anything: a list beyond its bounds is never shown to anybody.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_634_a_list_beyond_its_bounds_is_never_listed(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        let long =
            json!({"id": "w1", "command": "x".repeat(4097), "started_at": "2026-12-25T21:55:00Z"});
        for wrong in [
            now(&["w1", "w2", "w3", "w4"]),
            json!({"type": "watchers.now", "watchers": [long]}),
        ] {
            let mut runtime = f.runtime_for(&id).await?;
            runtime.send_json(&now(&["w1"])).await?;
            until_listed(f, &cookie, &id, &["w1"]).await?;
            runtime.send_json(&wrong).await?;
            // Refused as any frame that is wrong: the runtime hears it or loses its link.
            let heard = tokio::time::timeout(support::liveness(), runtime.error()).await?;
            assert!(!matches!(heard, Ok(code) if code != tqa_types::ErrorCode::InvalidFrame));
            let shown = listed(f, &cookie, &id).await?;
            assert!(
                shown.is_empty() || shown == [watcher("w1")],
                "listed: {shown:?}"
            );
            let _ = runtime.close().await;
            f.until_unlinked(&id).await?;
        }
        Ok(())
    }))
    .await
}
