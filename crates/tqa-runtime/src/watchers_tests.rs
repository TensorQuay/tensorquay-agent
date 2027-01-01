use super::{
    LAST_LINES, LINE_BYTES, Refused, StoppedBy, WAKE_BYTES, WAKE_LINES, WatcherEvent,
    WatcherSettings, Watchers,
};
use crate::SupervisedGroups;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

type TestResult = Result<(), Box<dyn std::error::Error>>;
type Events = mpsc::Receiver<(String, WatcherEvent)>;

/// Watchers in a fresh directory with `gap` between wakes, their events, and the groups the reaper spares.
type SetUp = (Watchers, Events, SupervisedGroups, tempfile::TempDir);
fn set_up(gap: Duration) -> Result<SetUp, std::io::Error> {
    let dir = tempfile::tempdir()?;
    let spared = SupervisedGroups::default();
    let (send, events) = mpsc::channel(64);
    let watchers = Watchers::new(
        WatcherSettings {
            workspace: dir.path().to_owned(),
            logs: dir.path().join("tqa-watch"),
            gap,
            max: super::MAX_WATCHERS,
        },
        spared.clone(),
        send,
        Arc::new(|_command: &mut tokio::process::Command| {}),
    );
    // As a session that lets watchers wake the task (RT-I-081).
    watchers.allow(true);
    Ok((watchers, events, spared, dir))
}

/// The next event within 5 s.
async fn next(events: &mut Events) -> Result<(String, WatcherEvent), Box<dyn std::error::Error>> {
    Ok(tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await?
        .ok_or("the events ended")?)
}

fn printed(lines: &[&str], left_out: u32) -> WatcherEvent {
    WatcherEvent::Printed {
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        left_out,
    }
}

/// Whether `pid` is gone or a zombie.
fn ended(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
        stat.rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z'))
    })
}

// TEST: RT-I-072
/// A watcher keeps running in a group the reaper spares, and the first line it prints wakes its task at once.
#[tokio::test]
async fn rt_i_072_a_watcher_is_spared_and_its_first_line_goes_at_once() -> TestResult {
    let (watchers, mut events, spared, _dir) = set_up(Duration::from_secs(10))?;
    let command = "echo 'New chat message: hello'; sleep 30";
    let started = Instant::now();
    assert_eq!(watchers.start(command).await?, "w1");
    assert_eq!(
        next(&mut events).await?,
        (
            "w1".into(),
            WatcherEvent::Started {
                command: command.into()
            }
        )
    );
    assert_eq!(
        next(&mut events).await?,
        ("w1".into(), printed(&["New chat message: hello"], 0))
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "at once: {:?}",
        started.elapsed()
    );
    let listed = watchers.list().await;
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].id.as_str(), listed[0].command.as_str()),
        ("w1", command)
    );
    assert!(
        spared.contains(listed[0].pid),
        "the reaper spares its group"
    );
    assert!(!ended(listed[0].pid), "it runs");
    watchers.stop("w1", StoppedBy::Agent).await?;
    Ok(())
}

// TEST: RT-I-072
/// Lines printed within the gap after a wake go together in the next one, at the gap's end and not before.
#[tokio::test]
async fn rt_i_072_lines_within_the_gap_go_together_in_the_next_wake() -> TestResult {
    let gap = Duration::from_millis(800);
    let (watchers, mut events, _spared, _dir) = set_up(gap)?;
    watchers
        .start("echo a; sleep 0.5; echo b; echo c; sleep 30")
        .await?;
    next(&mut events).await?;
    assert_eq!(next(&mut events).await?.1, printed(&["a"], 0));
    let first = Instant::now();
    assert_eq!(next(&mut events).await?.1, printed(&["b", "c"], 0));
    let waited = first.elapsed();
    assert!(
        waited + Duration::from_millis(100) >= gap,
        "not before the gap's end: {waited:?}"
    );
    assert!(
        waited < gap + Duration::from_secs(1),
        "at the gap's end: {waited:?}"
    );
    watchers.stop_all(StoppedBy::SandboxEnd).await;
    Ok(())
}

// TEST: RT-I-072
/// A wake holds at most 20 lines and 4 KiB, a line at most 1 KiB: what goes over is counted, never sent.
#[tokio::test]
async fn rt_i_072_a_wake_is_bounded() -> TestResult {
    let (watchers, mut events, _spared, _dir) = set_up(Duration::from_millis(600))?;
    watchers
        .start("echo first; sleep 0.5; for i in $(seq 1 30); do echo line$i; done; sleep 30")
        .await?;
    next(&mut events).await?;
    assert_eq!(next(&mut events).await?.1, printed(&["first"], 0));
    let lines: Vec<String> = (1..=30).map(|i| format!("line{i}")).collect();
    let kept: Vec<&str> = lines.iter().take(WAKE_LINES).map(String::as_str).collect();
    assert_eq!(next(&mut events).await?.1, printed(&kept, 10));
    watchers.stop_all(StoppedBy::SandboxEnd).await;

    let (watchers, mut events, _spared, _dir) = set_up(Duration::from_millis(600))?;
    watchers
        .start("echo first; sleep 0.5; for i in 1 2 3 4 5 6; do head -c 1500 /dev/zero | tr '\\000' x; echo; done; sleep 30")
        .await?;
    next(&mut events).await?;
    next(&mut events).await?;
    let WatcherEvent::Printed { lines, left_out } = next(&mut events).await?.1 else {
        return Err("not a print".into());
    };
    assert!(
        lines.iter().all(|line| line.len() <= LINE_BYTES),
        "each line cut to 1 KiB"
    );
    assert!(
        lines.iter().map(String::len).sum::<usize>() <= WAKE_BYTES,
        "4 KiB a wake"
    );
    assert_eq!(
        lines.len() + usize::try_from(left_out)?,
        6,
        "every line kept or counted"
    );
    assert!(left_out > 0);
    watchers.stop_all(StoppedBy::SandboxEnd).await;
    Ok(())
}

// TEST: RT-I-073
/// A watcher that exits wakes its task once, with its status and last stderr lines, which its log keeps; the reaper
/// spares it no longer and it is listed no longer.
#[tokio::test]
async fn rt_i_073_an_exit_wakes_once_with_its_status_and_last_lines() -> TestResult {
    let (watchers, mut events, spared, dir) = set_up(Duration::from_secs(10))?;
    watchers
        .start("sleep 0.5; for i in $(seq 1 25); do echo err$i >&2; done; exit 3")
        .await?;
    let pid = watchers.list().await.first().ok_or("not listed")?.pid;
    next(&mut events).await?;
    let (id, exited) = next(&mut events).await?;
    let last: Vec<String> = (25 - LAST_LINES + 1..=25)
        .map(|i| format!("err{i}"))
        .collect();
    assert_eq!(
        (id.as_str(), exited),
        (
            "w1",
            WatcherEvent::Exited {
                status: "exit status: 3".into(),
                last,
            }
        )
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(500), events.recv())
            .await
            .is_err(),
        "one wake"
    );
    let log = std::fs::read_to_string(dir.path().join("tqa-watch").join("w1.log"))?;
    assert!(
        log.contains("err1\n") && log.contains("err25\n"),
        "the log keeps stderr"
    );
    assert!(!spared.contains(pid), "spared no longer");
    assert!(watchers.list().await.is_empty());
    Ok(())
}

// TEST: RT-I-074
/// At most three watchers run for a task; a fourth is refused, and ids are never used again.
#[tokio::test]
async fn rt_i_074_at_most_three_watchers_run() -> TestResult {
    let (watchers, _events, _spared, _dir) = set_up(Duration::from_secs(10))?;
    for id in ["w1", "w2", "w3"] {
        assert_eq!(watchers.start("sleep 30").await?, id);
    }
    assert_eq!(
        watchers.start("sleep 30").await,
        Err(Refused::TooMany { max: 3 })
    );
    watchers.stop("w2", StoppedBy::Agent).await?;
    assert_eq!(watchers.start("sleep 30").await?, "w4");
    let ids: Vec<String> = watchers
        .list()
        .await
        .into_iter()
        .map(|listed| listed.id)
        .collect();
    assert_eq!(ids, ["w1", "w3", "w4"]);
    watchers.stop_all(StoppedBy::SandboxEnd).await;
    Ok(())
}

// TEST: RT-I-075
/// Stopping a watcher ends its whole group, a child it started too, and says who stopped it, with no exit wake; an
/// unknown id is refused.
#[tokio::test]
async fn rt_i_075_a_stop_ends_the_group_and_wakes_nothing() -> TestResult {
    let (watchers, mut events, spared, dir) = set_up(Duration::from_secs(10))?;
    let child = dir.path().join("child");
    watchers
        .start(&format!(
            "sleep 30 & echo $! > '{}'; sleep 30; :",
            child.display()
        ))
        .await?;
    next(&mut events).await?;
    let pid = watchers.list().await.first().ok_or("not listed")?.pid;
    let mut grandchild = None;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&child)
            && let Ok(number) = text.trim().parse::<i32>()
        {
            grandchild = Some(number);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let grandchild = grandchild.ok_or("the child never started")?;
    assert_eq!(
        watchers.stop("w9", StoppedBy::Agent).await,
        Err(Refused::NoSuchWatcher)
    );
    watchers.stop("w1", StoppedBy::Agent).await?;
    assert_eq!(
        next(&mut events).await?,
        (
            "w1".into(),
            WatcherEvent::Stopped {
                by: StoppedBy::Agent
            }
        )
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(500), events.recv())
            .await
            .is_err(),
        "no exit wake"
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while !(ended(pid) && ended(grandchild)) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ended(pid) && ended(grandchild), "the group ended");
    assert!(!spared.contains(pid));
    assert!(watchers.list().await.is_empty());
    Ok(())
}

// TEST: RT-I-075
/// A stop that comes just after the watcher exited by itself (its pipes still read, held open by a child it left)
/// isn't told "stopped": the exit stands, with its wake, and the stop says it had already ended (review of #270, F5).
#[tokio::test]
async fn rt_i_075_a_stop_after_the_watcher_s_own_exit_says_it_had_ended() -> TestResult {
    let (watchers, mut events, _spared, _dir) = set_up(Duration::from_secs(10))?;
    watchers.start("sleep 5 & exit 3").await?;
    next(&mut events).await?;
    let pid = watchers.list().await.first().ok_or("not listed")?.pid;
    // Its shell is reaped at its exit; the drain then reads its pipes for a moment.
    let deadline = Instant::now() + Duration::from_secs(3);
    while std::fs::metadata(format!("/proc/{pid}")).is_ok() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let stopped = watchers.stop("w1", StoppedBy::Agent).await;
    let (_, event) = next(&mut events).await?;
    let WatcherEvent::Exited { status, .. } = event else {
        return Err(
            format!("expected its exit, got {event:?} (the stop answered {stopped:?})").into(),
        );
    };
    assert_eq!(
        stopped,
        Err(Refused::Ended(status)),
        "the stop says it had already ended"
    );
    Ok(())
}

// TEST: RT-I-075
/// Stopping every watcher (the sandbox's end, the person's Stop watchers) stops each, each with its event.
#[tokio::test]
async fn rt_i_075_stop_all_stops_each_watcher() -> TestResult {
    let (watchers, mut events, _spared, _dir) = set_up(Duration::from_secs(10))?;
    watchers.start("sleep 30").await?;
    watchers.start("sleep 30").await?;
    next(&mut events).await?;
    next(&mut events).await?;
    watchers.stop_all(StoppedBy::Person).await;
    let mut stopped = vec![next(&mut events).await?, next(&mut events).await?];
    stopped.sort_by(|a, b| a.0.cmp(&b.0));
    let by = WatcherEvent::Stopped {
        by: StoppedBy::Person,
    };
    assert_eq!(stopped, [("w1".into(), by.clone()), ("w2".into(), by)]);
    assert!(watchers.list().await.is_empty());
    Ok(())
}

/// The lines of the next `wakes` wakes, each with when it came.
async fn wakes(
    events: &mut Events,
    wakes: usize,
) -> Result<Vec<(Instant, Vec<String>)>, Box<dyn std::error::Error>> {
    let mut told = Vec::new();
    while told.len() < wakes {
        if let (_, WatcherEvent::Printed { lines, .. }) = next(events).await? {
            told.push((Instant::now(), lines));
        }
    }
    Ok(told)
}

// TEST: RT-I-156
/// A report of several lines goes as one wake, also from a program whose every line leaves by itself: a Python watcher's
/// unbuffered prints, a shell's echoes. Its first line went alone, and the rest ten seconds later.
#[tokio::test]
async fn rt_i_156_a_report_of_several_lines_is_one_wake() -> TestResult {
    let python = "PYTHONUNBUFFERED=1 exec python3 -c '
import sys, time
for report in range(4):
    for line in range(3):
        print(f\"report {report} line {line}\")
        time.sleep(0.001)
    sys.stdout.flush()
    time.sleep(1)
time.sleep(30)'";
    let shell = "for report in 0 1 2 3; do for line in 0 1 2; do echo \"report $report line $line\"; sleep 0.001; done; sleep 1; done; sleep 30";
    for command in [python, shell] {
        let (watchers, mut events, _spared, _dir) = set_up(Duration::from_millis(400))?;
        watchers.start(command).await?;
        let told = wakes(&mut events, 4).await?;
        for (report, (_, lines)) in told.iter().enumerate() {
            let whole: Vec<String> = (0..3)
                .map(|line| format!("report {report} line {line}"))
                .collect();
            assert_eq!(*lines, whole, "{command}");
        }
        watchers.stop_all(StoppedBy::SandboxEnd).await;
    }
    Ok(())
}

// TEST: RT-I-156
/// A lone line still goes within a second of being printed.
#[tokio::test]
async fn rt_i_156_a_lone_line_goes_within_a_second() -> TestResult {
    let (watchers, mut events, _spared, _dir) = set_up(Duration::from_secs(10))?;
    watchers.start("date +%s%N; sleep 30").await?;
    let told = wakes(&mut events, 1).await?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let printed = Duration::from_nanos(told[0].1[0].parse()?);
    let waited = now.checked_sub(printed).ok_or("before it was printed")?;
    assert!(waited < Duration::from_secs(1), "{waited:?}");
    watchers.stop_all(StoppedBy::SandboxEnd).await;
    Ok(())
}

// TEST: RT-I-156
/// Lines that never pause put no wake off: the first goes after the settling time, then one goes each gap, no line twice or left.
#[tokio::test]
async fn rt_i_156_a_steady_stream_is_one_wake_a_gap() -> TestResult {
    let gap = Duration::from_secs(1);
    let (watchers, mut events, _spared, _dir) = set_up(gap)?;
    watchers
        .start("i=0; while :; do echo $i; i=$((i+1)); sleep 0.1; done")
        .await?;
    let told = wakes(&mut events, 4).await?;
    watchers.stop_all(StoppedBy::SandboxEnd).await;
    for pair in told.windows(2) {
        let between = pair[1].0 - pair[0].0;
        assert!(
            between + Duration::from_millis(150) >= gap && between < gap * 2,
            "one a gap: {between:?}"
        );
    }
    let lines: Vec<usize> = told
        .iter()
        .flat_map(|(_, lines)| lines)
        .map(|line| line.parse())
        .collect::<Result<_, _>>()?;
    assert_eq!(lines, (0..lines.len()).collect::<Vec<_>>());
    Ok(())
}

// TEST: RT-I-156
/// A watcher that prints its report and ends says all of it at once, as it ends.
#[tokio::test]
async fn rt_i_156_an_end_waits_for_nothing() -> TestResult {
    let (watchers, mut events, _spared, _dir) = set_up(Duration::from_secs(10))?;
    watchers.start("echo a; echo b; exit 3").await?;
    next(&mut events).await?;
    assert_eq!(next(&mut events).await?.1, printed(&["a", "b"], 0));
    let (_, ended) = next(&mut events).await?;
    assert!(matches!(ended, WatcherEvent::Exited { .. }), "{ended:?}");
    Ok(())
}
