//! RT-I-126 (18.6.6): the clean-up after a call and after a run has a thread of its own. At its process limit an environment
//! starts no other thread, so work given to the pool waits for as long as the limit holds: the clean-up, which could end
//! what holds it, gave up after a second, and at a run's end the runtime stopped, and its environment with it.
//! Alone in its process, as a reaper takes every child of it.
#![cfg(target_os = "linux")]
use rustix::{
    io::Errno,
    process::{Pid, test_kill_process},
};
use std::{os::unix::process::CommandExt as _, process::Command, sync::Arc};
use tqa_runtime::{ProcessCleanup as _, ProcessReaper, RuntimeLimits};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A child in a group of its own, as a command leaves one behind.
fn left_behind() -> Result<Pid, Box<dyn std::error::Error>> {
    let child = Command::new("sleep").arg("100").process_group(0).spawn()?;
    Ok(Pid::from_raw(i32::try_from(child.id())?).ok_or("a child's pid")?)
}

// TEST: RT-I-126
#[test]
fn rt_i_126_the_cleanup_ends_what_was_left_while_the_pool_can_take_no_work() -> TestResult {
    // One pool thread, and it is busy: work given to the pool waits, as where no thread can be started.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()?;
    runtime.block_on(async {
        let reaper = ProcessReaper::new(
            Arc::new(tqa_llm::SystemClock),
            Arc::new(tqa_llm::TokioSleeper),
            RuntimeLimits::RECOMMENDED,
        )?;
        let (free, held) = std::sync::mpsc::channel::<()>();
        let busy = tokio::task::spawn_blocking(move || held.recv().is_ok());
        for _ in 0..3 {
            let left = left_behind()?;
            test_kill_process(left)?;
            reaper.reap().await?;
            assert_eq!(test_kill_process(left), Err(Errno::SRCH), "it is gone");
        }
        // Control: the pool was busy all the time.
        assert!(!busy.is_finished(), "the pool's thread was free");
        free.send(())?;
        assert!(busy.await?);
        Ok::<_, Box<dyn std::error::Error>>(())
    })
}
