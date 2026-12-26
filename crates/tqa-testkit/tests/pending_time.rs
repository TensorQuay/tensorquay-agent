//! Pending waits are a deterministic barrier for transport tests that advance fake time.
use std::{sync::Arc, time::Duration};
use tqa_testkit::{FakeClock, FakeSleeper};
use tqa_types::Sleeper as _;
#[tokio::test]
async fn cancelled_sleep_disappears_from_pending_waits() {
    let sleeper = Arc::new(FakeSleeper::new(FakeClock::new()));
    let task_sleeper = sleeper.clone();
    let task = tokio::spawn(async move {
        task_sleeper.sleep(Duration::from_secs(5)).await;
    });
    tokio::task::yield_now().await;
    assert_eq!(sleeper.pending_durations(), vec![Duration::from_secs(5)]);
    task.abort();
    assert!(task.await.is_err());
    assert!(sleeper.pending_durations().is_empty());
}

// TEST: TK-U-067
/// A test that sees a wait listed may advance the clock at once: the wait ends. Before, about one in 2,500 was measured
/// from the advanced clock and never ended, and the test's own bound ran out somewhere else (26 December 2026).
#[test]
fn tk_u_067_a_wait_ends_with_an_advance_made_as_soon_as_it_is_listed() -> std::io::Result<()> {
    let delay = Duration::from_millis(125);
    for round in 0..30_000 {
        let clock = FakeClock::new();
        let sleeper = FakeSleeper::new(clock.clone());
        let mut wait = tokio_test::task::spawn(sleeper.sleep(delay));
        let ended = std::thread::scope(|scope| {
            let begun = scope.spawn(|| wait.poll().is_ready());
            while sleeper.pending_durations().is_empty() && !begun.is_finished() {
                std::hint::spin_loop();
            }
            clock.advance(delay)?;
            Ok::<_, std::io::Error>(begun.join().is_ok_and(|ready| ready))
        })?;
        assert!(
            ended || wait.poll().is_ready(),
            "round {round}: the wait missed the advance"
        );
    }
    Ok(())
}
