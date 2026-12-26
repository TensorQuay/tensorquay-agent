//! RT-I-108 to RT-I-112, RT-I-114 and RT-I-115: the write-ahead log on one link that stands for days. It was shortened only when the runtime
//! registered, so on an unbroken link it grew by every event to its limit of 64 MiB, though the gateway had stored them
//! all; then a run ended with the runtime, and a watcher's lines were lost without a word.
#[path = "support/fixture.rs"]
mod support;
use std::{path::PathBuf, time::Duration};
use support::*;
use tqa_context::{MAX_WAL_BYTES, Wal};
use tqa_runtime::watch_protocol::{Request, request};
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, Event, Seq, ServerFrame};

/// What the gateway has stored is dropped well under the limit. A quarter of it is the most these cases allow.
const SHORT: u64 = MAX_WAL_BYTES / 4;
/// Longer than any I/O bound: time for the runtime to ask again what is stored.
const LATER: Duration = Duration::from_secs(30);

fn log(f: &Fixture) -> PathBuf {
    f.directory.path().join("state").join("events.jsonl")
}

fn log_bytes(f: &Fixture) -> std::io::Result<u64> {
    Ok(std::fs::metadata(log(f))?.len())
}

/// Sequenced output that no projection reads.
fn output(seq: u64, bytes: usize) -> Result<ServerFrame, Box<dyn std::error::Error>> {
    Ok(ServerFrame::Event {
        seq: Seq::from(seq),
        run_id: None,
        step: None,
        ts: "2000-01-01T00:00:00Z".into(),
        event: Event::ToolOutput {
            call_id: "earlier".parse()?,
            chunk: 0,
            last: true,
            data: "x".repeat(bytes),
        },
    })
}

/// A log of exactly `size` bytes that the gateway hasn't got yet; returns its number of events.
fn written(f: &Fixture, size: u64) -> Result<usize, Box<dyn std::error::Error>> {
    const DATA: usize = 16 * 1024;
    // Longer than an event's own words, so the last event always fits the rest.
    const SPARE: u64 = 1024;
    let (mut wal, _) = Wal::open(&f.directory.path().join("state"))?;
    let mut seq = 0_u64;
    loop {
        let rest = size - log_bytes(f)?;
        if rest <= DATA as u64 + 2 * SPARE {
            break;
        }
        seq += 1;
        wal.append(&output(seq, DATA)?)?;
    }
    // The last two: one measures an event's own words, the other fills the rest to the byte.
    let before = log_bytes(f)?;
    seq += 1;
    wal.append(&output(seq, 1)?)?;
    let words = log_bytes(f)? - before - 1;
    let rest = size - log_bytes(f)?;
    // A sequence one digit longer stands twice in a record.
    let longer = 2 * ((seq + 1).to_string().len() - seq.to_string().len()) as u64;
    seq += 1;
    wal.append(&output(seq, usize::try_from(rest - words - longer)?)?)?;
    wal.sync()?;
    drop(wal);
    assert_eq!(log_bytes(f)?, size, "the log is as long as the case says");
    Ok(usize::try_from(seq)?)
}

/// Waits until the gateway has stored `events` of them.
async fn stored(f: &Fixture, events: usize) -> TestResult {
    tokio::time::timeout(
        tqa_testkit::deadline::scaled(Duration::from_mins(2)),
        async {
            while f.gateway.frame_count() < events {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        },
    )
    .await
    .map_err(|_| "the gateway never got the log")?;
    Ok(())
}

/// Waits for the runtime's first registration. It reads its log back before it dials, up to 64 MiB of it here, which took
/// more than the gateway's own 5 s with eight cases at once on three CPUs.
async fn registered(f: &Fixture) -> TestResult {
    let limit = tqa_testkit::deadline::scaled(Duration::from_mins(1));
    tokio::time::timeout(limit, async {
        while f.gateway.registrations() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "the runtime never registered")?;
    Ok(())
}

/// Gives the runtime time to learn what is stored and to shorten its log; whether it did is the case's to say.
async fn time_to_shorten(f: &Fixture) -> Result<bool, Box<dyn std::error::Error>> {
    time_passes(f, 20, LATER).await
}

/// Lets `steps` times `step` pass until the log is short, and says whether it is. No step is taken while real I/O is in
/// flight, whose bound runs on the same clock; the runtime's own short waits before it asks again don't hold it up.
async fn time_passes(
    f: &Fixture,
    steps: usize,
    step: Duration,
) -> Result<bool, Box<dyn std::error::Error>> {
    let io = tqa_runtime::RuntimeLimits::RECOMMENDED.io_timeout;
    for _ in 0..steps {
        if log_bytes(f)? <= SHORT {
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        wait_for(|| !f.sleeper.pending_durations().contains(&io)).await?;
        f.clock.advance(step)?;
    }
    Ok(log_bytes(f)? <= SHORT)
}

fn completed(f: &Fixture) -> usize {
    f.gateway
        .stored()
        .iter()
        .filter(|frame| {
            matches!(
                frame,
                ServerFrame::Event {
                    event: Event::RunCompleted { .. },
                    ..
                }
            )
        })
        .count()
}

/// The stored history has every sequence once, from the first.
fn whole(f: &Fixture) -> TestResult {
    for (index, frame) in f.gateway.stored().iter().enumerate() {
        let ServerFrame::Event { seq, .. } = frame else {
            return Err("only events were sent".into());
        };
        assert_eq!(*seq, Seq::from(index as u64 + 1), "no gap, none twice");
    }
    Ok(())
}

// TEST: RT-I-108
/// A log grown to its limit on one link, all of it stored at the gateway: the next message's run goes on to its end.
/// Before, its first events found the log full, and the whole runtime ended with it.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_108_a_run_goes_on_when_the_log_has_reached_its_limit_on_one_link() -> TestResult {
    let f = Fixture::new(vec![answer()]).await?;
    // Room for the message and not for its run.
    let events = written(&f, MAX_WAL_BYTES - 400)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    stored(&f, events).await?;
    let shortened = time_to_shorten(&f).await?;
    f.gateway.send(user()).await?;
    let ended = async {
        while completed(&f) == 0 && !task.is_finished() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(
        tqa_testkit::deadline::scaled(Duration::from_secs(30)),
        ended,
    )
    .await
    .map_err(|_| "the run neither ended nor failed")?;
    if completed(&f) == 0 {
        return Err(format!("the runtime ended with the run: {:?}", task.await?).into());
    }
    assert!(shortened, "what the gateway had stored was dropped");
    assert_eq!(f.gateway.registrations(), 1, "all on one link");
    whole(&f)?;
    stop(shutdown, task).await
}

// TEST: RT-I-108
/// The same outside a run: a watcher's line reaches the gateway. Before, it was dropped with a line in the runtime's own
/// log, the runtime went on, and nobody learnt that the task would never wake again.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_108_a_watcher_still_wakes_the_task_when_the_log_has_reached_its_limit() -> TestResult
{
    let f = Fixture::new(vec![answer()]).await?;
    // No room for even a watcher's start.
    let events = written(&f, MAX_WAL_BYTES - 40)?;
    f.gateway.set_bound(true);
    let name = format!("tqa-watch-rt-i-108-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    stored(&f, events).await?;
    time_to_shorten(&f).await?;
    start_watcher(&name, "echo news; sleep 30").await?;
    let woken = || {
        f.gateway.stored().iter().any(|frame| {
            matches!(frame, ServerFrame::Event { event: Event::WatcherWoke { watcher, lines, .. }, .. }
                if watcher == "w1" && lines == &["news".to_owned()])
        })
    };
    for _ in 0..200 {
        if woken() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        woken(),
        "the watcher's line never reached the gateway; the runtime {}",
        if task.is_finished() {
            "ended"
        } else {
            "went on as if nothing had happened"
        }
    );
    stop(shutdown, task).await
}

// TEST: RT-I-109
/// What the gateway hasn't stored stays in the log, however long it is and though the link is well: a gateway whose store
/// stands still reads the socket and answers pings (RT-I-033), so neither says that anything is stored.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_109_nothing_the_gateway_has_not_stored_leaves_the_log() -> TestResult {
    let f = Fixture::new(vec![]).await?;
    let events = written(&f, SHORT + 1024 * 1024)?;
    let before = std::fs::read(log(&f))?;
    f.gateway.set_bound(true);
    f.gateway.set_store_stalled(true);
    let (shutdown, task) = f.launch()?;
    registered(&f).await?;
    assert!(!time_to_shorten(&f).await?, "nothing is stored yet");
    assert_eq!(f.gateway.stored().len(), 0);
    let after = std::fs::read(log(&f))?;
    assert!(
        after.starts_with(&before),
        "every event is still in the log, as it was written"
    );
    f.gateway.set_store_stalled(false);
    stored(&f, events).await?;
    whole(&f)?;
    stop(shutdown, task).await
}

// TEST: RT-I-110
/// The log is shortened while the link stands, once the gateway has stored it; then a redial and the runs on both sides of
/// it neither lose an event nor send one twice, and a new runtime on the same state goes on from there.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_110_a_redial_and_a_restart_after_the_log_was_shortened_lose_nothing() -> TestResult {
    let f = Fixture::new(vec![answer(), answer(), answer()]).await?;
    let events = written(&f, SHORT + 1024 * 1024)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    stored(&f, events).await?;
    assert!(
        time_to_shorten(&f).await?,
        "the gateway has stored all of it and the link stands, but the log is still {} bytes long",
        log_bytes(&f)?
    );
    assert_eq!(f.gateway.registrations(), 1);
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) == 1).await?;
    f.gateway.disconnect();
    let delay = Duration::from_millis(125);
    wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
    f.clock.advance(delay)?;
    f.gateway.wait_for_registrations(2).await?;
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) == 2).await?;
    stop(shutdown, task).await?;
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(3).await?;
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) == 3).await?;
    whole(&f)?;
    stop(shutdown, task).await
}

/// Asks the runtime on `name` to start `command` as its first watcher. Watchers are off until the session is applied
/// (RT-I-081), and that comes after a long log has been read back, so it asks again until they are on.
async fn start_watcher(name: &str, command: &str) -> TestResult {
    let limit = tqa_testkit::deadline::scaled(Duration::from_mins(1));
    let started = tokio::time::timeout(limit, async {
        loop {
            let (name, asked) = (
                name.to_owned(),
                Request::Start {
                    command: command.into(),
                },
            );
            let reply = tokio::task::spawn_blocking(move || request(&name, &asked)).await??;
            let off = |error: &String| error.starts_with("watchers are off here");
            if !reply.error.as_ref().is_some_and(off) {
                return Ok::<_, Box<dyn std::error::Error>>(reply);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .map_err(|_| "watchers were never allowed")??;
    assert_eq!(started.id.as_deref(), Some("w1"), "{started:?}");
    Ok(())
}

/// What the gateway stored of the watcher, in order: its start, then each line of its wakes.
fn watched(f: &Fixture) -> Vec<String> {
    let mut seen = Vec::new();
    for frame in f.gateway.stored() {
        match frame {
            ServerFrame::Event {
                event: Event::WatcherStarted { watcher, .. },
                ..
            } => seen.push(format!("{watcher} started")),
            ServerFrame::Event {
                event: Event::WatcherWoke { lines, .. },
                ..
            } => seen.extend(lines),
            _ => {}
        }
    }
    seen
}

// TEST: RT-I-111
/// A log that is full of events the gateway hasn't stored yet can't be shortened: a watcher's start and lines wait,
/// and go in their order, once each, when the redial has emptied it. Before, both were dropped.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_111_a_watcher_s_lines_wait_for_room_and_go_after_the_redial() -> TestResult {
    let f = Fixture::new(vec![]).await?;
    let events = written(&f, MAX_WAL_BYTES - 40)?;
    f.gateway.set_bound(true);
    f.gateway.set_store_stalled(true);
    let name = format!("tqa-watch-rt-i-111-{}", std::process::id());
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.watch_socket.lock().map_err(|_| "lock")? = Some(name.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    registered(&f).await?;
    let printed = f.directory.path().join("workspace").join("printed");
    start_watcher(
        &name,
        "echo first; sleep 1; echo second; touch printed; sleep 30",
    )
    .await?;
    wait_for(|| printed.exists()).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!task.is_finished(), "the runtime goes on");
    assert_eq!(watched(&f), Vec::<String>::new(), "there was no room");
    f.gateway.set_store_stalled(false);
    stored(&f, events).await?;
    f.gateway.disconnect();
    let delay = Duration::from_millis(125);
    wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
    f.clock.advance(delay)?;
    f.gateway.wait_for_registrations(2).await?;
    // A watcher wakes its task at most once in ten seconds, so its second line comes that much after the first.
    let limit = tqa_testkit::deadline::scaled(Duration::from_secs(30));
    let all = async {
        while watched(&f).len() < 3 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let _ = tokio::time::timeout(limit, all).await;
    assert_eq!(watched(&f), ["w1 started", "first", "second"]);
    whole(&f)?;
    stop(shutdown, task).await
}

/// Lets the redial after a cut link go.
async fn redial(f: &Fixture, registrations: usize) -> TestResult {
    f.gateway.disconnect();
    let delay = Duration::from_millis(125);
    wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
    f.clock.advance(delay)?;
    f.gateway.wait_for_registrations(registrations).await?;
    Ok(())
}

// TEST: RT-I-112
/// A gateway whose database was restored from a backup is behind what the log has dropped: what lies between is in
/// neither. The runtime ends rather than leave a gap, and so does the next one on the same log; nothing after the gap is
/// stored. With the logs moved aside, as both ways back do it (deploy/README.md, `upgrade.sh --back`), the task goes on from
/// the backup.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_112_a_gateway_restored_behind_the_log_gets_no_gap_and_goes_on_without_the_log()
-> TestResult {
    let f = Fixture::new(vec![answer(), answer(), answer()]).await?;
    let events = written(&f, SHORT + 1024 * 1024)?;
    f.gateway.set_bound(true);
    let (_, task) = f.launch()?;
    stored(&f, events).await?;
    assert!(time_to_shorten(&f).await?, "the log was never shortened");
    let backup = events - 10;
    f.gateway.restore_through(Seq::from(u64::try_from(backup)?));
    redial(&f, 2).await?;
    // The log is empty, so nothing shows the gap before the next event.
    f.gateway.send(user()).await?;
    let bound = tqa_testkit::deadline::scaled(Duration::from_secs(30));
    assert_eq!(
        tokio::time::timeout(bound, task).await??,
        Err(tqa_runtime::RuntimeError::History)
    );
    assert_eq!(f.gateway.stored().len(), backup, "nothing after the gap");

    let (_, task) = f.launch()?;
    assert_eq!(
        tokio::time::timeout(bound, task).await??,
        Err(tqa_runtime::RuntimeError::History),
        "the next runtime finds the same log"
    );
    assert_eq!(f.gateway.stored().len(), backup);

    let state = f.directory.path().join("state");
    std::fs::rename(&state, f.directory.path().join("state-before-restore"))?;
    std::fs::create_dir(&state)?;
    let registered = f.gateway.registrations();
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(registered + 1).await?;
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) == 1).await?;
    whole(&f)?;
    stop(shutdown, task).await
}

/// What is left of the log for the runs below: room for a run's start and end, not for its answer.
const LITTLE: u64 = 40 * 1024;

/// An answer longer than [`LITTLE`].
fn long_answer() -> Script {
    Script::new(vec![Scripted::Text("word ".repeat(1600)); 8])
}

/// Whether the log holds an event of this kind.
fn logged(f: &Fixture, kind: &str) -> bool {
    std::fs::read_to_string(log(f)).is_ok_and(|text| text.contains(&format!("\"type\":\"{kind}\"")))
}

type Launched = (
    tokio_util::sync::CancellationToken,
    tokio::task::JoinHandle<Result<(), tqa_runtime::RuntimeError>>,
);

/// A run that begins while the log is nearly full of what the gateway hasn't stored: it has begun and goes no further.
async fn run_without_room(f: &Fixture) -> Result<(usize, Launched), Box<dyn std::error::Error>> {
    let events = written(f, MAX_WAL_BYTES - LITTLE)?;
    f.gateway.set_bound(true);
    f.gateway.set_store_stalled(true);
    let (shutdown, task) = f.launch()?;
    registered(f).await?;
    f.gateway.send(user()).await?;
    let limit = tqa_testkit::deadline::scaled(Duration::from_mins(1));
    let begun = async {
        while !logged(f, "run.started") && !task.is_finished() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(limit, begun)
        .await
        .map_err(|_| "the run never began")?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    if task.is_finished() {
        return Err(format!("the runtime ended with the run: {:?}", task.await?).into());
    }
    assert!(!logged(f, "run.completed"), "it waits");
    Ok((events, (shutdown, task)))
}

// TEST: RT-I-114
/// A run that is faster than the gateway stores fills the log: it waits for room and goes on, all of it stored once. Before,
/// the whole runtime ended with it, and the task's watchers and open programs with that.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_114_a_run_waits_for_room_in_the_log() -> TestResult {
    let f = Fixture::new(vec![long_answer()]).await?;
    let (events, (shutdown, task)) = run_without_room(&f).await?;
    f.gateway.set_store_stalled(false);
    stored(&f, events).await?;
    assert!(
        time_passes(&f, 40, Duration::from_secs(1)).await?,
        "the log was shortened"
    );
    wait_for(|| completed(&f) == 1).await?;
    assert_eq!(f.gateway.registrations(), 1, "all on one link");
    whole(&f)?;
    stop(shutdown, task).await
}

// TEST: RT-I-114
/// Stop ends the wait: the run is over at once, and its end has its place in the log.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_114_a_stop_ends_the_wait_for_room() -> TestResult {
    let f = Fixture::new(vec![long_answer(), answer()]).await?;
    let (events, (shutdown, task)) = run_without_room(&f).await?;
    let text = std::fs::read_to_string(log(&f))?;
    let started: serde_json::Value = text
        .lines()
        .rev()
        .find(|line| line.contains("\"type\":\"run.started\""))
        .map(serde_json::from_str)
        .ok_or("no run in the log")??;
    let run_id = serde_json::from_value(started["frame"]["event"]["run_id"].clone())?;
    f.gateway.send(ClientFrame::RunCancel { run_id }).await?;
    wait_for(|| logged(&f, "run.cancelled")).await?;
    f.gateway.set_store_stalled(false);
    stored(&f, events).await?;
    assert!(time_passes(&f, 40, Duration::from_secs(1)).await?);
    f.gateway.send(user()).await?;
    wait_for(|| completed(&f) == 1).await?;
    whole(&f)?;
    stop(shutdown, task).await
}

// TEST: RT-I-114
/// A gateway that stores nothing for longer than a run waits: the runtime ends, as before, rather than wait for good.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_114_the_wait_for_room_has_an_end() -> TestResult {
    let f = Fixture::new(vec![long_answer()]).await?;
    let (_, (_, task)) = run_without_room(&f).await?;
    for _ in 0..90 {
        if task.is_finished() {
            break;
        }
        let _ = time_passes(&f, 1, Duration::from_secs(1)).await?;
    }
    let limit = tqa_testkit::deadline::scaled(Duration::from_secs(10));
    let ended = tokio::time::timeout(limit, task).await??;
    assert!(
        matches!(&ended, Err(tqa_runtime::RuntimeError::Io(cause)) if cause.no_room()),
        "{ended:?}"
    );
    Ok(())
}

// TEST: RT-I-115
/// "Not stored yet" is asked again a second later, not half a minute: a loud run fills the log in less.
#[tokio::test(flavor = "multi_thread")]
async fn rt_i_115_what_was_not_stored_yet_is_asked_again_soon() -> TestResult {
    let f = Fixture::new(vec![]).await?;
    let events = written(&f, SHORT + 1024 * 1024)?;
    f.gateway.set_bound(true);
    f.gateway.set_store_stalled(true);
    let (shutdown, task) = f.launch()?;
    registered(&f).await?;
    // Asked, and told that the last one isn't stored yet: the wait for the next question is the only new sleep.
    let asked = |f: &Fixture| {
        f.gateway
            .requests()
            .iter()
            .filter(|request| request.path == "/runtime/history")
            .count()
    };
    let before = asked(&f);
    let limit = tqa_testkit::deadline::scaled(Duration::from_mins(1));
    tokio::time::timeout(limit, async {
        while asked(&f) == before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| "it never asked")?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    f.gateway.set_store_stalled(false);
    stored(&f, events).await?;
    assert!(
        time_passes(&f, 3, Duration::from_secs(1)).await?,
        "the log is still {} bytes long",
        log_bytes(&f)?
    );
    whole(&f)?;
    stop(shutdown, task).await
}
