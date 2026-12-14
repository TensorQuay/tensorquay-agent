//! GW-I-429: a runtime link that ends while its append is committing still gets that frame to the open client
//! streams. The 18.5.0 candidate's soak (14 Dec 2026) failed at 8.9 h: when a 35 s network cut on a task's sandbox
//! ended, the gateway read the frames the runtime had buffered and began committing them, then its link loop returned
//! on a failed send (the connection was reset) and dropped that append after its COMMIT had gone out. The frames were
//! stored and never published; the runtime redialled and went on after them, and an open stream of the task got
//! `seq_gap` on its next frame. Every early return of the loop drops a pending append the same way; this test ends the
//! link as a sandbox's teardown does (its credential revoked), the one way a test can time exactly, while a deferred
//! trigger holds the commit itself (not the insert, which a dropped append rolls back) until the test lets it go.
#[path = "support/fixture.rs"]
mod support;

use sqlx::PgPool;
use std::time::{Duration, Instant};
use support::TestResult;
use tqa_types::ServerFrame;

/// The advisory lock a held commit waits for.
const COMMIT_LOCK: i64 = 4_290_429;

/// Makes every commit that inserted an event wait for [`COMMIT_LOCK`] while another session holds it.
async fn stall_commits_on_the_lock(pool: &PgPool) -> TestResult {
    // The key is COMMIT_LOCK's (a literal: sqlx takes no formatted statement).
    sqlx::query(
        "CREATE FUNCTION gw_i_429_wait() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN PERFORM pg_advisory_xact_lock_shared(4290429); RETURN NULL; END $$",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "CREATE CONSTRAINT TRIGGER gw_i_429_wait AFTER INSERT ON events DEFERRABLE INITIALLY DEFERRED \
         FOR EACH ROW EXECUTE FUNCTION gw_i_429_wait()",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Takes [`COMMIT_LOCK`] on a connection of its own and keeps it until the connection is told to let go.
async fn hold_commits(
    pool: &PgPool,
) -> Result<
    (
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<Result<(), sqlx::Error>>,
    ),
    Box<dyn std::error::Error>,
> {
    let mut connection = pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(COMMIT_LOCK)
        .execute(&mut *connection)
        .await?;
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let held = tokio::spawn(async move {
        let _ = released.await;
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(COMMIT_LOCK)
            .execute(&mut *connection)
            .await?;
        Ok(())
    });
    Ok((release, held))
}

/// Waits until a commit is held on [`COMMIT_LOCK`]: the append's COMMIT has reached the database.
async fn until_a_commit_waits(pool: &PgPool) -> TestResult {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND NOT granted",
        )
        .fetch_one(pool)
        .await?;
        if waiting > 0 {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err("the append's commit never reached the lock".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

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
