//! GW-I-430: a redial's resend of a frame its old link stored meanwhile is answered as stored. The review of the
//! GW-I-429 change found the window: an old link's append of frame N may still be waiting for its admission (the
//! task's append semaphore) or for a pool connection when the runtime redials. The new link then reads N-1 as the last
//! stored sequence, the runtime sends N again, the old append stores N (and publishes it), and the new N used to be
//! refused as a duplicate, so the runtime reconnected once more. Now a refused part is compared with what is stored
//! under its sequences: frames stored exactly as sent count as stored, without a second publication (an open page
//! stream treats a later duplicate as a gap), and a different frame is still refused. Nothing waits at the redial, so
//! the runtime's fixed configuration wait (5 s) is never at stake.
//!
//! The hold: the test takes the task's append admission itself (`Gateway::hold_appends`, the semaphore every append
//! of the task waits on before it opens its transaction), so frame 2's append waits exactly where the window is,
//! without any row lock held. A roundtrip after frame 2 shows the old link has read it (its loop reads in order).
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::time::{Duration, Instant};
use support::TestResult;
use tqa_types::ServerFrame;

/// The runtime's fixed wait for its configuration after it dials (tqa-runtime's `RECOMMENDED.io_timeout`).
const RUNTIME_CONFIGURATION_WAIT: Duration = Duration::from_secs(5);

/// How long the long hold keeps the old link's append from its admission: past the runtime's configuration wait,
/// within the append's own bound (the gateway's io timeout, 10 s).
const LONG_HOLD: Duration = Duration::from_secs(7);

/// How long a stream or link is watched for a frame that must not come.
const QUIET: Duration = Duration::from_millis(500);

/// The next sequenced frame on the stream; a notice is skipped, and an error frame (such as `seq_gap`) fails.
async fn next_sequence(
    stream: &mut support::stream::Stream,
) -> Result<u64, Box<dyn std::error::Error>> {
    loop {
        match stream.next().await? {
            (Some(sequence), _) => return Ok(sequence.to_string().parse()?),
            (None, ServerFrame::SessionReady { .. }) => {}
            (None, frame) => return Err(format!("the open stream got {frame:?}").into()),
        }
    }
}

/// The text of each stored frame, in order, read one frame at a time (a test may set `page_size` to 1).
async fn journal(
    fixture: &support::Fixture,
    id: &tqa_types::ConversationId,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut texts = Vec::new();
    while let [frame] = fixture
        .gateway
        .events()
        .read(id, u64::try_from(texts.len())?.into(), 1)
        .await?
        .as_slice()
    {
        texts.push(match frame {
            ServerFrame::Event {
                event: tqa_types::Event::TextDelta { text },
                ..
            } => text.clone(),
            other => format!("{other:?}"),
        });
    }
    Ok(texts)
}

/// Frame 1 stored and seen by an open stream, then frame 2 sent on the old link while its append is held at the
/// admission; then the runtime redials. Answers the stream, the old and new links, the hold, and how long the redial
/// took to get its configuration.
async fn redial_while_frame_two_is_held(
    fixture: &support::Fixture,
    created: &tqa_gateway::Conversation,
    cookie: &str,
) -> Result<
    (
        support::stream::Stream,
        support::runtime::Runtime,
        support::runtime::Runtime,
        tqa_gateway::AppendHold,
        Duration,
    ),
    Box<dyn std::error::Error>,
> {
    let id = &created.id;
    let mut old = fixture.runtime(created).await?;
    let mut stream = fixture.stream(id, cookie, 0).await?;
    old.send(&support::frame(1, "stored")).await?;
    assert_eq!(next_sequence(&mut stream).await?, 1);

    let hold = fixture.gateway.hold_appends(id).await?;
    old.send(&support::frame(2, "in flight at the redial"))
        .await?;
    old.roundtrip().await?;
    let dialled = Instant::now();
    let new = fixture.runtime_for(id).await?;
    let configured = dialled.elapsed();
    assert_eq!(
        new.config["last_stored_seq"], 1,
        "the redial reads what is stored, without waiting for the old link's append"
    );
    Ok((stream, old, new, hold, configured))
}

// TEST: GW-I-430
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_430_a_resend_of_a_frame_the_old_link_stored_is_answered_as_stored_and_published_once(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |fixture| {
        let (owner, cookie) = fixture.admin().await?;
        let created = fixture.conversation(owner.id).await?;
        let id = &created.id;
        let (mut stream, old, mut new, hold, _) =
            redial_while_frame_two_is_held(fixture, &created, &cookie).await?;
        // As the runtime does: resend what its journal holds after the stored sequence, frame 2, identical.
        new.send(&support::frame(2, "in flight at the redial"))
            .await?;
        new.roundtrip().await?;
        drop(hold);
        drop(old);
        new.send(&support::frame(3, "after the redial")).await?;
        fixture.until_sequence(id, 3).await?;
        assert!(
            new.try_action(QUIET).await?.is_none(),
            "the new link gets no refusal"
        );
        new.roundtrip().await?;
        assert_eq!(
            journal(fixture, id).await?,
            ["stored", "in flight at the redial", "after the redial"],
            "the journal holds 1 to 3 once each"
        );
        assert_eq!(
            next_sequence(&mut stream).await?,
            2,
            "the open stream sees frame 2"
        );
        assert_eq!(
            next_sequence(&mut stream).await?,
            3,
            "frame 2 exactly once: a second publication ends the stream as a gap"
        );
        assert!(
            tokio::time::timeout(QUIET, next_sequence(&mut stream))
                .await
                .is_err(),
            "the stream stays open with nothing more"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-430
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_430_an_old_append_held_past_the_runtimes_configuration_wait_delays_no_redial(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |fixture| {
        let (owner, cookie) = fixture.admin().await?;
        let created = fixture.conversation(owner.id).await?;
        let id = &created.id;
        let held_since = Instant::now();
        let (_stream, old, mut new, hold, configured) =
            redial_while_frame_two_is_held(fixture, &created, &cookie).await?;
        assert!(
            configured < RUNTIME_CONFIGURATION_WAIT,
            "the redial has its configuration at once ({configured:?}), well inside the runtime's wait"
        );
        new.send(&support::frame(2, "in flight at the redial"))
            .await?;
        new.roundtrip().await?;
        tokio::time::sleep(LONG_HOLD.saturating_sub(held_since.elapsed())).await;
        drop(hold);
        drop(old);
        new.send(&support::frame(3, "after the redial")).await?;
        fixture.until_sequence(id, 3).await?;
        assert!(
            new.try_action(QUIET).await?.is_none(),
            "the resend held as long is still answered as stored"
        );
        assert_eq!(
            journal(fixture, id).await?,
            ["stored", "in flight at the redial", "after the redial"]
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-430
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_430_a_different_frame_under_a_stored_sequence_is_still_refused(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |fixture| {
        let (owner, _) = fixture.admin().await?;
        let created = fixture.conversation(owner.id).await?;
        let id = &created.id;
        let mut old = fixture.runtime(&created).await?;
        old.send(&support::frame(1, "stored")).await?;
        old.send(&support::frame(2, "stored second")).await?;
        fixture.until_sequence(id, 2).await?;
        drop(old);
        let mut new = fixture.runtime_for(id).await?;
        new.send(&support::frame(2, "a different second")).await?;
        assert_eq!(new.error().await?, tqa_types::ErrorCode::SeqGap);
        new.closed().await?;
        assert_eq!(
            journal(fixture, id).await?,
            ["stored", "stored second"],
            "the stored frame stays as it was"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-430
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_430_a_resend_longer_than_a_page_is_answered_as_stored_to_its_end(
    pool: PgPool,
) -> TestResult {
    // A batch holds up to 256 frames; `[limits] page_size` may be as low as 1.
    support::run_configured(pool, None, "[limits]\npage_size=1\n", async |fixture| {
        let (owner, cookie) = fixture.admin().await?;
        let created = fixture.conversation(owner.id).await?;
        let id = &created.id;
        let events = fixture.gateway.events();
        events.append(id, support::frame(1, "stored")).await?;
        events.append(id, support::frame(2, "stored too")).await?;
        let mut stream = fixture.stream(id, &cookie, 2).await?;
        events
            .receive_batch_for_test(
                id,
                vec![
                    support::frame(1, "stored"),
                    support::frame(2, "stored too"),
                    support::frame(3, "new"),
                ],
            )
            .await?;
        assert_eq!(
            journal(fixture, id).await?,
            ["stored", "stored too", "new"],
            "frames 1 and 2 counted page by page, frame 3 appended"
        );
        assert_eq!(next_sequence(&mut stream).await?, 3, "frame 3 published");
        assert!(
            tokio::time::timeout(QUIET, next_sequence(&mut stream))
                .await
                .is_err(),
            "nothing published twice"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-430
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_430_after_a_restart_a_resend_of_a_stored_frame_is_refused_and_the_stream_stays_in_order(
    pool: PgPool,
) -> TestResult {
    support::run_restarting(pool, async |fixture| {
        let (owner, cookie) = fixture.admin().await?;
        let created = fixture.conversation(owner.id).await?;
        let id = created.id.clone();
        fixture
            .gateway
            .events()
            .append_batch(
                &id,
                vec![support::frame(1, "one"), support::frame(2, "two")],
            )
            .await?;
        fixture.restart().await?;
        let mut stream = fixture.stream(&id, &cookie, 0).await?;
        assert_eq!(next_sequence(&mut stream).await?, 1);
        assert_eq!(next_sequence(&mut stream).await?, 2);
        // This gateway has published nothing of the task: frame 2 is stored, not known published, so it is refused
        // (the runtime reconnects once), never counted.
        assert!(
            matches!(
                fixture
                    .gateway
                    .events()
                    .receive_batch_for_test(&id, vec![support::frame(2, "two")])
                    .await,
                Err(tqa_gateway::GatewayError::Protocol(
                    tqa_types::ErrorCode::SeqGap
                ))
            ),
            "a stored frame this gateway never published is refused"
        );
        fixture
            .gateway
            .events()
            .receive_batch_for_test(&id, vec![support::frame(3, "three")])
            .await?;
        assert_eq!(
            next_sequence(&mut stream).await?,
            3,
            "the stream goes on in order"
        );
        assert!(
            tokio::time::timeout(QUIET, next_sequence(&mut stream))
                .await
                .is_err(),
            "nothing else"
        );
        Ok(())
    })
    .await
}
