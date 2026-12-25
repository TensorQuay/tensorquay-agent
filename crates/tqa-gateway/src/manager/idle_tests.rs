use super::Idle;
use std::time::Duration;
use tqa_types::{Event, Seq, ServerFrame};

#[tokio::test(start_paused = true)]
async fn gw_i_010_activity_is_lifecycle_only_and_terminal_restarts_the_full_window()
-> Result<(), Box<dyn std::error::Error>> {
    let window = Duration::from_mins(10);
    let mut idle = Idle::new(std::sync::Arc::new(crate::manager::SystemClock::new()));
    tokio::time::advance(window).await;
    assert!(idle.expired(window));
    let run_id: tqa_types::RunId = "run-clock".parse()?;
    idle.observe(&frame(Event::RunStarted {
        run_id: run_id.clone(),
    }))?;
    tokio::time::advance(window * 2).await;
    idle.observe(&ServerFrame::Heartbeat {
        run_id: run_id.clone(),
    })?;
    assert!(!idle.expired(window));
    idle.observe(&frame(Event::RunCompleted { run_id }))?;
    tokio::time::advance(
        window
            .checked_sub(Duration::from_secs(1))
            .ok_or("invalid window")?,
    )
    .await;
    assert!(!idle.expired(window));
    idle.observe(&frame(Event::TextDelta {
        text: "late text".into(),
    }))?;
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(idle.expired(window));
    idle.action(time::OffsetDateTime::UNIX_EPOCH);
    assert!(!idle.expired(window));
    Ok(())
}

fn frame(event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: 1.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

fn fresh() -> Idle {
    Idle::new(std::sync::Arc::new(crate::manager::SystemClock::new()))
}

#[tokio::test(start_paused = true)]
async fn gw_i_066_an_idle_sandbox_is_retired_at_its_lifetime() {
    use super::Lifetime;
    let cap = Duration::from_hours(1);
    let mut idle = fresh();
    tokio::time::advance(cap.saturating_sub(Duration::from_secs(1))).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Within);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Retire);
}

#[tokio::test(start_paused = true)]
async fn gw_i_066_a_busy_sandbox_gets_the_grace_then_is_retired_busy()
-> Result<(), Box<dyn std::error::Error>> {
    use super::{LIFETIME_GRACE, Lifetime};
    let cap = Duration::from_hours(1);
    let mut idle = fresh();
    idle.observe(&frame(Event::RunStarted {
        run_id: "run-busy".parse()?,
    }))?;
    tokio::time::advance(cap.saturating_sub(Duration::from_secs(1))).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Within, "never before the cap");
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Grace);
    tokio::time::advance(LIFETIME_GRACE.saturating_sub(Duration::from_secs(1))).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Grace);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(idle.lifetime(cap), Lifetime::RetireBusy);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn gw_i_066_a_run_that_ends_within_the_grace_retires_as_idle()
-> Result<(), Box<dyn std::error::Error>> {
    use super::Lifetime;
    let cap = Duration::from_hours(1);
    let mut idle = fresh();
    let run_id: tqa_types::RunId = "run-ends".parse()?;
    idle.observe(&frame(Event::RunStarted {
        run_id: run_id.clone(),
    }))?;
    tokio::time::advance(cap + Duration::from_secs(30)).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Grace);
    idle.observe(&frame(Event::RunCompleted { run_id }))?;
    assert_eq!(idle.lifetime(cap), Lifetime::Retire);
    Ok(())
}

fn at(ts: &str, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: 1.into(),
        run_id: None,
        step: None,
        ts: ts.into(),
        event,
    }
}

// TEST: GW-U-248
/// A sandbox whose watcher runs isn't idle (ADR-0042): from its watcher's start to its end, then idle time counts from
/// that end. A watcher journaled before this sandbox started was an earlier sandbox's and keeps nothing; a sandbox
/// started again has none.
#[tokio::test(start_paused = true)]
async fn gw_u_248_a_running_watcher_keeps_its_sandbox_from_idling()
-> Result<(), Box<dyn std::error::Error>> {
    let window = Duration::from_mins(10);
    let instant =
        |ts: &str| time::OffsetDateTime::parse(ts, &time::format_description::well_known::Rfc3339);
    let started = instant("2026-12-12T10:00:00Z")?;
    let watcher = |name: &str| Event::WatcherStarted {
        watcher: name.into(),
        command: "watch".into(),
    };
    let ended = |name: &str| Event::WatcherEnded {
        watcher: name.into(),
        reason: tqa_types::WatcherEndReason::StoppedByAgent,
        status: None,
    };
    let mut idle = fresh();
    idle.instance(started, Seq::ZERO);
    idle.observe(&at("2026-12-12T10:01:00Z", watcher("w1")))?;
    tokio::time::advance(window * 3).await;
    assert!(!idle.expired(window), "its watcher runs");
    idle.observe(&at("2026-12-12T10:40:00Z", ended("w1")))?;
    tokio::time::advance(window.saturating_sub(Duration::from_secs(1))).await;
    assert!(
        !idle.expired(window),
        "idle time counts from the watcher's end"
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(idle.expired(window));

    // An earlier sandbox's watcher, journaled before this one started, never ended: it keeps nothing.
    let mut idle = fresh();
    idle.instance(started, Seq::ZERO);
    idle.observe(&at("2026-12-12T09:00:00Z", watcher("w1")))?;
    tokio::time::advance(window).await;
    assert!(idle.expired(window));

    // A sandbox started again has no watcher.
    let mut idle = fresh();
    idle.instance(started, Seq::ZERO);
    idle.observe(&at("2026-12-12T10:01:00Z", watcher("w2")))?;
    idle.instance(instant("2026-12-12T11:00:00Z")?, Seq::ZERO);
    tokio::time::advance(window).await;
    assert!(idle.expired(window), "a new instance");
    idle.observe(&at("2026-12-12T11:01:00Z", watcher("w1")))?;
    idle.started_now();
    tokio::time::advance(window).await;
    assert!(idle.expired(window), "a recreated sandbox");

    // Journaled a moment before this sandbox's record, within what the clocks may differ by: still the earlier one's, by
    // its place in the journal (GW-I-537).
    let mut idle = fresh();
    idle.instance(started, 1.into());
    idle.observe(&at("2026-12-12T09:59:55Z", watcher("w1")))?;
    tokio::time::advance(window).await;
    assert!(idle.expired(window), "the earlier sandbox's, by its place");

    // The record stays for the sandbox that replaces a lost one, and says from where its own watchers count.
    let mut idle = fresh();
    idle.instance(started, Seq::ZERO);
    idle.observe(&at("2026-12-12T10:01:00Z", watcher("w1")))?;
    tokio::time::advance(window).await;
    assert!(!idle.expired(window), "its watcher runs");
    idle.instance(started, 1.into());
    assert!(idle.expired(window), "the lost sandbox's watcher");
    Ok(())
}

// TEST: GW-U-315
/// No rule of the gateway's own ends a sandbox while one of its watchers runs, its lifetime no more than idle time
/// (ADR-0042, amended 25 Dec 2026): idle or with a run, for days, and it goes on taking work. Once the last one ended the
/// lifetime counts from there, so a run that stops its watcher to start another isn't cut.
#[tokio::test(start_paused = true)]
async fn gw_u_315_a_running_watcher_keeps_its_sandbox_past_the_lifetime()
-> Result<(), Box<dyn std::error::Error>> {
    use super::{LIFETIME_GRACE, Lifetime};
    let cap = Duration::from_hours(8);
    let watcher = |name: &str| Event::WatcherStarted {
        watcher: name.into(),
        command: "watch".into(),
    };
    let ended = |name: &str| Event::WatcherEnded {
        watcher: name.into(),
        reason: tqa_types::WatcherEndReason::StoppedByAgent,
        status: None,
    };
    let mut idle = fresh();
    idle.observe(&frame(watcher("w1")))?;
    idle.observe(&frame(watcher("w2")))?;
    tokio::time::advance(cap * 9).await;
    assert_eq!(
        idle.lifetime(cap),
        Lifetime::Within,
        "idle, its watchers run"
    );
    assert!(!idle.past_lifetime(), "what waits for it goes to it");
    let run_id: tqa_types::RunId = "run-woken".parse()?;
    idle.observe(&frame(Event::RunStarted {
        run_id: run_id.clone(),
    }))?;
    tokio::time::advance(LIFETIME_GRACE * 2).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Within, "at work, they run");
    idle.observe(&frame(ended("w1")))?;
    assert_eq!(idle.lifetime(cap), Lifetime::Within, "the other one runs");

    // The run stops the last one, to start another: neither cut nor in its grace.
    idle.observe(&frame(ended("w2")))?;
    tokio::time::advance(LIFETIME_GRACE * 2).await;
    assert_eq!(
        idle.lifetime(cap),
        Lifetime::Within,
        "just after the last one"
    );
    assert!(!idle.past_lifetime());
    idle.observe(&frame(Event::RunCompleted { run_id }))?;
    tokio::time::advance(cap).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Retire, "a lifetime after it");
    assert!(idle.past_lifetime());

    // Found running at a start, its age counts the watcher's end already: reading the journal again adds nothing to it.
    let mut found = fresh();
    found.adopted(cap, cap, 1.into());
    found.observe(&frame(watcher("w1")))?;
    assert_eq!(
        found.lifetime(cap),
        Lifetime::Within,
        "read so far: it runs"
    );
    found.observe(&frame(ended("w1")))?;
    assert_eq!(
        found.lifetime(cap),
        Lifetime::Retire,
        "it ended long before"
    );
    Ok(())
}

// TEST: GW-U-270
/// A sandbox found running at the gateway's start goes on from the age it had, though the gateway's clock has only just
/// begun; one past its lifetime reaches it now, so a busy one gets the whole grace; a replacement starts at 0 again.
#[tokio::test(start_paused = true)]
async fn gw_u_270_an_adopted_sandbox_keeps_its_age() -> Result<(), Box<dyn std::error::Error>> {
    use super::{LIFETIME_GRACE, Lifetime};
    let cap = Duration::from_hours(1);
    let mut idle = fresh();
    idle.adopted(Duration::from_mins(40), cap, Seq::ZERO);
    assert!(!idle.past_lifetime());
    tokio::time::advance(Duration::from_mins(19)).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Within);
    tokio::time::advance(Duration::from_mins(1)).await;
    assert_eq!(idle.lifetime(cap), Lifetime::Retire);

    let mut busy = fresh();
    busy.adopted(cap * 5, cap, Seq::ZERO);
    assert!(
        busy.past_lifetime(),
        "it would take new work in the first pass"
    );
    busy.observe(&frame(Event::RunStarted {
        run_id: "run-adopted".parse()?,
    }))?;
    assert_eq!(busy.lifetime(cap), Lifetime::Grace);
    tokio::time::advance(LIFETIME_GRACE.saturating_sub(Duration::from_secs(1))).await;
    assert_eq!(busy.lifetime(cap), Lifetime::Grace);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(busy.lifetime(cap), Lifetime::RetireBusy);

    busy.started_now();
    assert!(!busy.past_lifetime());
    assert_eq!(busy.lifetime(cap), Lifetime::Within, "a replacement is new");
    Ok(())
}

// TEST: GW-I-588
/// A sandbox without a link may stand for hours with nothing waiting or a run open, and a pass comes four times a second:
/// the database is asked at two minutes, then every 5 s.
#[tokio::test(start_paused = true)]
async fn gw_i_588_whether_work_waits_is_asked_every_five_seconds() {
    let (pass, wait, every) = (
        Duration::from_millis(250),
        Duration::from_mins(2),
        Duration::from_secs(5),
    );
    let mut idle = fresh();
    let mut asked = Vec::new();
    for at in 0..(10 * 60 * 4) {
        if idle.asks_if_work_waits(wait, every, false) {
            asked.push(pass * at);
        }
        tokio::time::advance(pass).await;
    }
    assert_eq!(asked.first(), Some(&wait), "at once when the time is over");
    assert_eq!(asked.len(), (10 - 2) * 60 / 5, "{asked:?}");
    // Held by a person, never; at the hand-back at once.
    for _ in 0..40 {
        assert!(!idle.asks_if_work_waits(wait, every, true));
        tokio::time::advance(pass).await;
    }
    assert!(idle.asks_if_work_waits(wait, every, false));
    // A replacement's time starts anew, though its link goes before the first pass that looks.
    // The next question is due.
    tokio::time::advance(every).await;
    idle.started_now();
    assert!(!idle.asks_if_work_waits(wait, every, false));
}
