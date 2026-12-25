//! A link that went silent without a close: its network was cut, the gateway gave it up, and the close never arrived. An
//! idle runtime sends nothing, so nothing tells it. After `link_silence` without anything from the gateway it asks with
//! a ping of its own, and dials anew only when that isn't answered within `io_timeout` (RT-I-095, RT-I-096). A gateway
//! that is only late, or a machine that was paused, never costs a good link.
#[path = "support/fixture.rs"]
mod support;
use std::time::Duration;
use support::*;
use tqa_runtime::{
    Runtime, RuntimeLimits,
    testing::{PROBE_WAIT, SILENCE_WAIT},
};
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, Event, Seq, ServerFrame};

type RuntimeTask = (
    tokio_util::sync::CancellationToken,
    tokio::task::JoinHandle<Result<(), tqa_runtime::RuntimeError>>,
);

const LIMITS: RuntimeLimits = RuntimeLimits::RECOMMENDED;
/// The first backoff after a lost link: the fixture's jitter is half of the full-jitter span.
const FIRST_BACKOFF: Duration = Duration::from_millis(125);

/// Launches with the runtime image's own limits, the silence included (the shared fixture's never ends), and waits until
/// the link is registered and idle.
async fn linked(f: &Fixture) -> Result<RuntimeTask, Box<dyn std::error::Error>> {
    f.gateway.set_bound(true);
    let mut deps = f.deps()?;
    deps.limits = LIMITS;
    let runtime = Runtime::new(deps)?;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let token = shutdown.clone();
    let task = tokio::spawn(async move { runtime.run(token).await });
    f.gateway.wait_for_registrations(1).await?;
    settled(f).await?;
    Ok((shutdown, task))
}

/// How many waits of `io_timeout` guard real I/O now; the probe's own lasts as long and has a name.
fn guards(f: &Fixture) -> usize {
    let pending = f.sleeper.pending_durations();
    let long = pending.iter().filter(|wait| **wait == LIMITS.io_timeout);
    long.count()
        .saturating_sub(usize::from(f.sleeper.pending_named(PROBE_WAIT)))
}

/// Waits until the link's loop waits for the gateway, with no real I/O under way.
async fn settled(f: &Fixture) -> TestResult {
    wait_for(|| {
        let waits = f.sleeper.pending_named(SILENCE_WAIT) || f.sleeper.pending_named(PROBE_WAIT);
        waits && guards(f) == 0
    })
    .await
    .map_err(|_| "the link sets no limit to the gateway's silence".into())
}

/// Lets every task run on what has already happened, so that a thing that wrongly happens is seen.
async fn quiet() {
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
}

/// How often the runtime has begun to wait for the gateway's next word: once more each time it heard something.
fn heard(f: &Fixture) -> usize {
    let begun = f.sleeper.durations();
    begun
        .iter()
        .filter(|wait| **wait == LIMITS.link_silence)
        .count()
}

/// Nothing comes for `silence`; then the runtime's ping goes out, unanswered. Returns with the ping in flight.
async fn asked_after(f: &Fixture, silence: Duration) -> TestResult {
    let second = Duration::from_secs(1);
    settled(f).await?;
    f.clock.advance(silence.saturating_sub(second))?;
    quiet().await;
    assert!(!f.sleeper.pending_named(PROBE_WAIT), "asked too early");
    f.clock.advance(second)?;
    wait_for(|| f.sleeper.pending_named(PROBE_WAIT)).await?;
    settled(f).await
}

/// The ping in flight stays unanswered: the link is given up after `io_timeout`, not before, and dialled anew.
async fn given_up(f: &Fixture) -> TestResult {
    let (second, before) = (Duration::from_secs(1), f.gateway.registrations());
    f.clock.advance(LIMITS.io_timeout.saturating_sub(second))?;
    quiet().await;
    assert!(
        f.sleeper.pending_named(PROBE_WAIT),
        "the pong still has time"
    );
    f.clock.advance(second)?;
    wait_for(|| f.sleeper.pending_durations().contains(&FIRST_BACKOFF)).await?;
    assert_eq!(f.gateway.registrations(), before);
    f.clock.advance(FIRST_BACKOFF)?;
    Ok(())
}

/// The run lifecycle events the gateway stored, by name.
fn runs(f: &Fixture) -> Vec<String> {
    f.gateway
        .stored()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event { event, .. } => Some(event_name(event)),
            _ => None,
        })
        .filter(|name| name.starts_with("run."))
        .collect()
}

// TEST: RT-I-095
#[tokio::test]
async fn rt_i_095_a_link_silent_without_a_close_is_dialled_anew_and_works() -> TestResult {
    let f = Fixture::in_memory(vec![answer()]).await?;
    let (shutdown, task) = linked(&f).await?;
    f.gateway.go_silent();
    asked_after(&f, LIMITS.link_silence).await?;
    given_up(&f).await?;
    f.gateway.wait_for_registrations(2).await?;
    settled(&f).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    assert_eq!(runs(&f), ["run.started", "run.completed"]);
    assert_eq!(f.gateway.registrations(), 2);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-095
#[tokio::test]
async fn rt_i_095_the_gateways_own_pings_keep_the_runtime_from_asking() -> TestResult {
    let f = Fixture::in_memory(vec![]).await?;
    let (shutdown, task) = linked(&f).await?;
    for _ in 0..20 {
        settled(&f).await?;
        let before = heard(&f);
        f.clock.advance(Duration::from_secs(30))?;
        f.gateway.ping().await?;
        wait_for(|| heard(&f) > before).await?;
    }
    assert_eq!((f.gateway.pings(), f.gateway.registrations()), (0, 1));
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-095
#[tokio::test]
async fn rt_i_095_a_gateway_whose_pings_are_lost_is_asked_and_the_link_stays() -> TestResult {
    let f = Fixture::in_memory(vec![]).await?;
    let (shutdown, task) = linked(&f).await?;
    for minute in 1..=5 {
        settled(&f).await?;
        let before = heard(&f);
        f.clock.advance(LIMITS.link_silence)?;
        wait_for(|| heard(&f) > before && !f.sleeper.pending_named(PROBE_WAIT)).await?;
        assert_eq!(f.gateway.pings(), minute, "one ping, answered");
    }
    assert_eq!(f.gateway.registrations(), 1);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-095
#[tokio::test]
async fn rt_i_095_the_silence_counts_from_the_last_thing_received() -> TestResult {
    let f = Fixture::in_memory(vec![]).await?;
    let (shutdown, task) = linked(&f).await?;
    // 50 s after the registration a frame comes that asks for nothing.
    f.clock.advance(Duration::from_secs(50))?;
    let before = heard(&f);
    f.gateway
        .send(ClientFrame::RunCancel {
            run_id: "no-such-run".parse()?,
        })
        .await?;
    wait_for(|| heard(&f) > before).await?;
    f.gateway.go_silent();
    asked_after(&f, LIMITS.link_silence).await?;
    given_up(&f).await?;
    f.gateway.wait_for_registrations(2).await?;
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-095
/// A frame that comes while the ping waits is no answer to it: the link is given up all the same.
#[tokio::test]
async fn rt_i_095_a_frame_is_no_answer_to_the_ping() -> TestResult {
    let f = Fixture::in_memory(vec![answer()]).await?;
    let (shutdown, task) = linked(&f).await?;
    f.gateway.go_deaf();
    asked_after(&f, LIMITS.link_silence).await?;
    // The frame is a message, and its whole run goes on what came: it did arrive.
    f.gateway.send(user()).await?;
    let journal = f.directory.path().join("state/events.jsonl");
    wait_for(|| std::fs::read_to_string(&journal).is_ok_and(|all| all.contains("run.completed")))
        .await?;
    settled(&f).await?;
    given_up(&f).await?;
    f.gateway.wait_for_registrations(2).await?;
    f.wait_event("run.completed").await?;
    assert_eq!(runs(&f), ["run.started", "run.completed"]);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-095
#[tokio::test]
async fn rt_i_095_a_paused_machine_that_wakes_asks_at_most_once_and_keeps_its_link() -> TestResult {
    let f = Fixture::in_memory(vec![]).await?;
    let (shutdown, task) = linked(&f).await?;
    // The whole pause passes at once, and the gateway's ping is there as the machine wakes.
    f.clock.advance(Duration::from_secs(145))?;
    f.gateway.ping().await?;
    quiet().await;
    settled(&f).await?;
    wait_for(|| !f.sleeper.pending_named(PROBE_WAIT)).await?;
    assert!(f.gateway.pings() <= 1, "{} pings", f.gateway.pings());
    assert_eq!(f.gateway.registrations(), 1);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-096
#[tokio::test]
async fn rt_i_096_a_run_that_writes_into_a_silent_link_loses_and_doubles_nothing() -> TestResult {
    let later = Duration::from_secs(10);
    let script = Script::new(vec![
        Scripted::Text("before".into()),
        Scripted::Delay(later),
        Scripted::Text(" and after".into()),
    ]);
    let f = Fixture::in_memory(vec![script]).await?;
    let (shutdown, task) = linked(&f).await?;
    f.gateway.send(user()).await?;
    f.wait_event("text.delta").await?;
    f.gateway.go_silent();
    // The model's path is another connection: the run goes on and ends, its frames written into the silence.
    wait_for(|| f.sleeper.pending_durations().contains(&later) && guards(&f) == 0).await?;
    f.clock.advance(later)?;
    let journal = f.directory.path().join("state/events.jsonl");
    wait_for(|| std::fs::read_to_string(&journal).is_ok_and(|all| all.contains("run.completed")))
        .await?;
    assert_eq!(runs(&f), ["run.started"], "the gateway heard no more");
    // The silence counts from the message, 10 s ago.
    asked_after(&f, LIMITS.link_silence.saturating_sub(later)).await?;
    given_up(&f).await?;
    f.gateway.wait_for_registrations(2).await?;
    wait_for(|| runs(&f).len() >= 2).await?;
    assert_eq!(runs(&f), ["run.started", "run.completed"]);
    let sequences: Vec<Seq> = f
        .gateway
        .stored()
        .iter()
        .filter_map(|frame| match frame {
            ServerFrame::Event { seq, .. } => Some(*seq),
            _ => None,
        })
        .collect();
    let expected: Vec<Seq> = (1..).map(Seq::from).take(sequences.len()).collect();
    assert_eq!(sequences, expected, "every event once, in order");
    let answers = f.gateway.stored().into_iter().filter(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::ModelCompleted { .. },
                ..
            }
        )
    });
    assert_eq!(answers.count(), 1);
    assert_eq!(f.gateway.model_requests().len(), 1, "one run, one call");
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-096
#[tokio::test]
async fn rt_i_096_redials_go_on_while_the_gateway_is_away_and_link_once_it_is_back() -> TestResult {
    let f = Fixture::in_memory(vec![]).await?;
    let (shutdown, task) = linked(&f).await?;
    f.gateway.go_silent();
    asked_after(&f, LIMITS.link_silence).await?;
    // Only now that the link is silent: the fake closes one that isn't yet as it goes away.
    f.gateway.set_link_available(false);
    given_up(&f).await?;
    let mut away = Duration::ZERO;
    while away < Duration::from_mins(5) {
        // Between two dials the only short wait is the backoff; a dial under way is bounded by `io_timeout`.
        let mut next = None;
        wait_for(|| {
            let pending = f.sleeper.pending_durations();
            next = pending
                .into_iter()
                .filter(|wait| *wait < LIMITS.io_timeout)
                .min();
            next.is_some() && guards(&f) == 0
        })
        .await?;
        let next = next.ok_or("no backoff")?;
        let begun = f.sleeper.durations().len();
        f.clock.advance(next)?;
        wait_for(|| f.sleeper.durations().len() > begun).await?;
        away += next;
        assert!(!task.is_finished(), "the runtime dials on");
    }
    assert_eq!(f.gateway.registrations(), 1);
    f.gateway.set_link_available(true);
    wait_for(|| {
        // The backoff under way, then a dial that registers.
        let waits = f.sleeper.pending_durations();
        let backoff = waits
            .into_iter()
            .filter(|wait| *wait < LIMITS.io_timeout)
            .min();
        if let Some(backoff) = backoff
            && guards(&f) == 0
        {
            return f.clock.advance(backoff).is_err() || f.gateway.registrations() == 2;
        }
        f.gateway.registrations() == 2
    })
    .await?;
    settled(&f).await?;
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-096
#[tokio::test]
async fn rt_i_096_a_sandbox_replaced_meanwhile_ends_cleanly_at_its_redial() -> TestResult {
    let f = Fixture::in_memory(vec![]).await?;
    let (_shutdown, task) = linked(&f).await?;
    f.gateway.go_silent();
    // Its token is gone, or its address is another one now.
    f.gateway.set_bound(false);
    asked_after(&f, LIMITS.link_silence).await?;
    given_up(&f).await?;
    tokio::time::timeout(tqa_testkit::deadline::scaled(Duration::from_secs(5)), task).await???;
    assert_eq!(f.gateway.registrations(), 1);
    f.gateway.shutdown().await?;
    Ok(())
}
