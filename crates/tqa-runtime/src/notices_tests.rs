//! RT-I-129, the queue: what of the watchers' notices may stand in a run, and in which order.
use super::Notices;
use tqa_types::{Event, WatcherEndReason, WatcherExit};

fn started(watcher: &str) -> Event {
    Event::WatcherStarted {
        watcher: watcher.into(),
        command: "watch.sh".into(),
    }
}

fn woke(watcher: &str, exit: Option<WatcherExit>) -> Event {
    Event::WatcherWoke {
        watcher: watcher.into(),
        lines: Vec::new(),
        left_out: 0,
        exit,
    }
}

fn ended(watcher: &str, reason: WatcherEndReason) -> Event {
    Event::WatcherEnded {
        watcher: watcher.into(),
        reason,
        status: None,
    }
}

/// What a run writes, one after another, and what is left for after it.
fn split(waiting: Vec<Event>) -> (Vec<Event>, Vec<Event>) {
    let notices = Notices::default();
    notices.queue().extend(waiting);
    let mut written = Vec::new();
    while let Some(event) = notices.in_run() {
        // The same one until it is written.
        assert_eq!(notices.in_run().as_ref(), Some(&event));
        notices.written(&event);
        written.push(event);
    }
    let left = notices.queue().iter().cloned().collect();
    (written, left)
}

// TEST: RT-I-129
#[test]
fn rt_i_129_a_run_writes_starts_and_stops_and_leaves_every_wake() {
    let stop = || ended("w1", WatcherEndReason::StoppedByAgent);
    let other = || woke("w2", None);
    assert_eq!(
        split(vec![started("w1"), started("w2"), other(), stop()]),
        (vec![started("w1"), started("w2"), stop()], vec![other()])
    );
    assert_eq!(split(Vec::new()), (Vec::new(), Vec::new()));
}

// TEST: RT-I-129
#[test]
fn rt_i_129_an_end_never_overtakes_its_watcher_s_wake() {
    let exit = || {
        woke(
            "w1",
            Some(WatcherExit {
                status: "exit status: 0".into(),
                last: Vec::new(),
            }),
        )
    };
    let end = || ended("w1", WatcherEndReason::Exited);
    assert_eq!(
        split(vec![started("w1"), exit(), end(), started("w2")]),
        (vec![started("w1"), started("w2")], vec![exit(), end()])
    );
}
