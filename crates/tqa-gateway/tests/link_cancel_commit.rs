//! GW-I-429: a runtime link that ends while its append is committing still gets that frame to the open client
//! streams. The 18.5.0 candidate's soak (14 Dec 2026) failed at 8.9 h: when a 35 s network cut on a task's sandbox
//! ended, the gateway read the frames the runtime had buffered and began committing them, then its link loop returned
//! on a failed send (the connection was reset) and dropped that append after its COMMIT had gone out. The frames were
//! stored and never published; the runtime redialled and went on after them, and an open stream of the task got
//! `seq_gap` on its next frame. Every early return of the loop drops a pending append the same way; this test ends the
//! link as a sandbox's teardown does (its credential revoked), the one way a test can time exactly, while a deferred
//! trigger holds the commit itself (not the insert, which a dropped append rolls back) until the test lets it go.
#[path = "support/held_commit.rs"]
mod held_commit;
#[path = "support/fixture.rs"]
mod support;

use held_commit::{hold_commits, stall_commits_on_the_lock, until_a_commit_waits};
use sqlx::PgPool;
use support::TestResult;
use tqa_types::ServerFrame;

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

// TEST: GW-I-429
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_429_a_link_ended_mid_commit_keeps_every_frame_for_the_open_streams(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |fixture| {
        let (owner, cookie) = fixture.admin().await?;
        let created = fixture.conversation(owner.id).await?;
        let id = &created.id;
        let mut runtime = fixture.runtime(&created).await?;
        let mut first = fixture.stream(id, &cookie, 0).await?;
        let mut second = fixture.stream(id, &cookie, 0).await?;
        runtime.send(&support::frame(1, "before the cut")).await?;
        assert_eq!(next_sequence(&mut first).await?, 1);
        assert_eq!(next_sequence(&mut second).await?, 1);

        stall_commits_on_the_lock(&fixture.pool).await?;
        let (release, held) = hold_commits(&fixture.pool).await?;
        runtime
            .send(&support::frame(2, "committing when the link ends"))
            .await?;
        until_a_commit_waits(&fixture.pool).await?;
        // The sandbox's teardown revokes its credential, which ends its link mid-commit.
        fixture
            .gateway
            .runtime_tokens()
            .revoke(&runtime.sandbox)
            .await?;
        drop(runtime);
        let _ = release.send(());
        held.await??;
        fixture.until_sequence(id, 2).await?;
        // The next runtime goes on after what is stored; its frame takes the journal's own path.
        fixture
            .gateway
            .events()
            .append(id, support::frame(3, "from the next runtime"))
            .await?;
        fixture.until_sequence(id, 3).await?;
        for stream in [&mut first, &mut second] {
            assert_eq!(
                next_sequence(stream).await?,
                2,
                "the committed frame reaches the open stream"
            );
            assert_eq!(next_sequence(stream).await?, 3);
        }
        Ok(())
    })
    .await
}
