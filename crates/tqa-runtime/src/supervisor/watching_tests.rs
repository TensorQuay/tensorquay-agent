//! RT-I-080, the forwarder's queue: what waits for the gate while a run goes on (ADR-0042 point 2, amended 13 Dec 2026).
use super::{WAITING, WAKE_BYTES, WAKE_LINES, take};
use crate::watchers::{StoppedBy, WatcherEvent};
use std::collections::VecDeque;
use tqa_types::{Event, WatcherEndReason};

fn printed(lines: &[&str], left_out: u32) -> WatcherEvent {
    WatcherEvent::Printed {
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        left_out,
    }
}

/// Each waiting wake's watcher, lines and left-out count, in order.
fn wakes(waiting: &VecDeque<Event>) -> Vec<(String, Vec<String>, u32)> {
    waiting
        .iter()
        .filter_map(|event| match event {
            Event::WatcherWoke {
                watcher,
                lines,
                left_out,
                ..
            } => Some((watcher.clone(), lines.clone(), *left_out)),
            _ => None,
        })
        .collect()
}

// TEST: RT-I-080
#[test]
fn rt_i_080_a_watcher_s_waiting_wakes_join_within_one_wake_s_bounds() {
    let mut waiting = VecDeque::new();
    take("w1".into(), printed(&["a"], 0), &mut waiting);
    take("w2".into(), printed(&["x"], 0), &mut waiting);
    take("w1".into(), printed(&["b", "c"], 2), &mut waiting);
    assert_eq!(
        wakes(&waiting),
        vec![
            ("w1".into(), vec!["a".into(), "b".into(), "c".into()], 2),
            ("w2".into(), vec!["x".into()], 0),
        ]
    );
    // Past the bounds the first lines stay and the rest are counted.
    let many: Vec<String> = (0..WAKE_LINES).map(|n| format!("line {n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    take("w2".into(), printed(&many, 0), &mut waiting);
    let w2 = &wakes(&waiting)[1];
    assert_eq!(w2.1.len(), WAKE_LINES);
    assert_eq!(w2.1.first().map(String::as_str), Some("x"));
    assert_eq!(w2.2, 1, "one line over the bound");
    let long = "y".repeat(WAKE_BYTES);
    take("w1".into(), printed(&[&long], 0), &mut waiting);
    assert_eq!(
        wakes(&waiting)[0].2,
        3,
        "a line past the byte bound is counted"
    );
}

// TEST: RT-I-080
#[test]
fn rt_i_080_an_exit_closes_its_wake_and_a_later_line_waits_apart() {
    let mut waiting = VecDeque::new();
    take("w1".into(), printed(&["a"], 0), &mut waiting);
    take(
        "w1".into(),
        WatcherEvent::Exited {
            status: "exit status: 0".into(),
            last: Vec::new(),
        },
        &mut waiting,
    );
    assert!(matches!(
        waiting.iter().collect::<Vec<_>>().as_slice(),
        [
            Event::WatcherWoke { exit: None, .. },
            Event::WatcherWoke { exit: Some(_), .. },
            Event::WatcherEnded {
                reason: WatcherEndReason::Exited,
                ..
            },
        ]
    ));
}

// TEST: RT-I-080
#[test]
fn rt_i_080_a_stop_takes_the_watcher_s_waiting_wakes_but_the_sandbox_s_end_keeps_them() {
    for (by, kept) in [
        (StoppedBy::Agent, false),
        (StoppedBy::Person, false),
        (StoppedBy::SandboxEnd, true),
    ] {
        let mut waiting = VecDeque::new();
        take(
            "w1".into(),
            WatcherEvent::Started {
                command: "watch.sh".into(),
            },
            &mut waiting,
        );
        take("w1".into(), printed(&["news"], 0), &mut waiting);
        take("w2".into(), printed(&["other"], 0), &mut waiting);
        take("w1".into(), WatcherEvent::Stopped { by }, &mut waiting);
        let watchers: Vec<String> = wakes(&waiting)
            .into_iter()
            .map(|(watcher, ..)| watcher)
            .collect();
        let expected: Vec<String> = if kept {
            vec!["w1".into(), "w2".into()]
        } else {
            vec!["w2".into()]
        };
        assert_eq!(watchers, expected, "{by:?}");
        assert!(
            matches!(waiting.front(), Some(Event::WatcherStarted { .. })),
            "{by:?}"
        );
        assert!(
            matches!(waiting.back(), Some(Event::WatcherEnded { .. })),
            "{by:?}"
        );
    }
}

// TEST: RT-I-111
#[test]
fn rt_i_111_what_waits_is_bounded_and_lines_go_before_a_start_or_an_end() {
    let mut waiting = VecDeque::new();
    let started = |n: usize| WatcherEvent::Started {
        command: format!("watch {n}"),
    };
    take("w0".into(), started(0), &mut waiting);
    take("w0".into(), printed(&["first"], 0), &mut waiting);
    take("w1".into(), printed(&["second"], 0), &mut waiting);
    for n in 2..WAITING {
        take(format!("w{n}"), started(n), &mut waiting);
    }
    assert_eq!(waiting.len(), WAITING);
    assert_eq!(
        wakes(&waiting),
        vec![("w1".into(), vec!["second".into()], 0)],
        "the oldest lines went"
    );
    assert!(
        matches!(waiting.front(), Some(Event::WatcherStarted { watcher, .. }) if watcher == "w0"),
        "the first start stays"
    );
}
