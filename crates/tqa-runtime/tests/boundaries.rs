//! RT-I-001/007: failed registration, corrupt history and unknown route protocols fail closed.
#[path = "support/fixture.rs"]
mod support;
use std::time::Duration;
use support::*;
use tqa_runtime::{Runtime, RuntimeError};
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, ErrorCode, Event, Seq, ServerFrame};

#[tokio::test]
async fn rt_i_001_unknown_configuration_field_reports_protocol_error_and_exits_two() -> TestResult {
    for nested in [false, true] {
        let f = Fixture::new(vec![answer()]).await?;
        let mut config = serde_json::to_value(session()?)?;
        let object = if nested {
            &mut config["limits"]
        } else {
            &mut config
        };
        object["future_output_cap"] = serde_json::json!("untrusted-fixture-value");
        f.gateway.first_frame(serde_json::to_string(&config)?)?;
        f.gateway.set_bound(true);
        let (shutdown, mut task) = f.launch()?;
        let result = tokio::time::timeout(
            tqa_testkit::deadline::scaled(Duration::from_secs(5)),
            &mut task,
        )
        .await;
        shutdown.cancel();
        let error = result??.err().ok_or("unknown limits must fail closed")?;
        assert_eq!(error.exit_code(), 2);
        wait_for(|| !f.gateway.frames().is_empty()).await?;
        let frames = f.gateway.frames();
        assert_eq!(frames.len(), 1);
        let ServerFrame::Error {
            target: None,
            seq,
            code,
            message,
            retryable,
            cause: None,
        } = &frames[0]
        else {
            return Err("expected one unsequenced configuration error".into());
        };
        assert_eq!(*seq, None);
        assert_eq!(*code, ErrorCode::UnsupportedProtocol);
        assert!(!retryable);
        assert!(message.contains("future_output_cap"));
        assert!(!message.contains("untrusted-fixture-value"));
        assert!(f.gateway.stored().is_empty());
        assert!(f.gateway.model_requests().is_empty());
        assert!(
            !f.gateway
                .requests()
                .iter()
                .any(|r| r.path == "/runtime/history")
        );
        f.gateway.shutdown().await?;
    }
    Ok(())
}

#[tokio::test]
async fn rt_i_001_unbound_token_exits_three_at_the_sixty_second_deadline() -> TestResult {
    let f = Fixture::new(vec![]).await?;
    let (_, task) = f.launch()?;
    wait_for(|| {
        f.sleeper
            .pending_durations()
            .contains(&Duration::from_millis(125))
    })
    .await?;
    f.clock.advance(Duration::from_mins(1))?;
    let error = tokio::time::timeout(tqa_testkit::deadline::scaled(Duration::from_secs(5)), task)
        .await??
        .err()
        .ok_or("unexpected registration")?;
    assert_eq!(error, RuntimeError::StartDeadline);
    assert_eq!(error.exit_code(), 3);
    assert_eq!(
        error.to_string(),
        "the gateway never accepted the runtime token"
    );
    assert!(f.gateway.stored().is_empty());
    f.gateway.shutdown().await?;
    Ok(())
}

/// Names the step whose bounded wait failed: each waits 5 s of real time for milliseconds of work, so a miss is a hang
/// at that step, not slowness (TEST-PLAN §19a, this test's timeout under load).
fn at<E: std::fmt::Display>(step: &'static str) -> impl FnOnce(E) -> Box<dyn std::error::Error> {
    move |error| format!("{step}: {error}").into()
}

#[tokio::test]
async fn rt_i_001_first_frame_must_be_session_config_before_history_or_actions() -> TestResult {
    let f = Fixture::new(vec![answer()]).await?;
    f.gateway.set_bound(true);
    f.gateway.first_frame(serde_json::to_string(&user())?)?;
    let (shutdown, task) = f.launch()?;
    f.gateway
        .wait_for_registrations(1)
        .await
        .map_err(at("the first registration"))?;
    wait_for(|| {
        f.sleeper
            .pending_durations()
            .contains(&Duration::from_millis(125))
    })
    .await
    .map_err(at("the refused link's 125 ms redial wait"))?;
    assert!(
        !f.gateway
            .requests()
            .iter()
            .any(|r| r.path == "/runtime/history")
    );
    assert!(f.gateway.model_requests().is_empty());
    f.clock.advance(Duration::from_millis(125))?;
    f.gateway
        .wait_for_registrations(2)
        .await
        .map_err(at("the redial's registration"))?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed")
        .await
        .map_err(at("run.completed"))?;
    stop(shutdown, task)
        .await
        .map_err(at("the runtime's stop"))?;
    f.gateway.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rt_i_001_history_gap_is_fatal_and_never_calls_the_model() -> TestResult {
    let history = vec![ServerFrame::Event {
        seq: Seq::from(2),
        run_id: None,
        step: None,
        ts: "2000-01-01T00:00:00Z".into(),
        event: Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: "question".into(),
            attachments: vec![],
        },
    }];
    let f = Fixture::with_history(vec![answer()], history).await?;
    f.gateway.set_bound(true);
    let (_, task) = f.launch()?;
    assert_eq!(
        tokio::time::timeout(tqa_testkit::deadline::scaled(Duration::from_secs(5)), task).await??,
        Err(RuntimeError::History)
    );
    assert!(f.gateway.model_requests().is_empty());
    assert!(f.gateway.frames().is_empty());
    f.gateway.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rt_i_007_an_unknown_route_protocol_fails_closed_without_relay_traffic() -> TestResult {
    // A protocol this runtime cannot speak is refused when the configuration is parsed.
    let f = Fixture::new(vec![answer()]).await?;
    let mut config = serde_json::to_value(session()?)?;
    config["route"]["protocol"] = serde_json::json!("future_protocol");
    f.gateway.first_frame(serde_json::to_string(&config)?)?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    let result =
        tokio::time::timeout(tqa_testkit::deadline::scaled(Duration::from_secs(5)), task).await;
    shutdown.cancel();
    let error = result??
        .err()
        .ok_or("an unknown protocol must fail closed")?;
    assert_eq!(error.exit_code(), 2, "a configuration error is not retried");
    // The error frame's recording can follow the runtime's exit (the instrumented run on CI's runner read none).
    wait_for(|| !f.gateway.frames().is_empty())
        .await
        .map_err(|error| format!("no error frame after the exit: {error}"))?;
    let frames = f.gateway.frames();
    assert!(
        matches!(
            frames.as_slice(),
            [ServerFrame::Error { code: ErrorCode::UnsupportedProtocol, message, .. }]
                if message.starts_with("unsupported session.config")
        ),
        "{frames:?}"
    );
    assert!(f.gateway.model_requests().is_empty());
    assert!(f.gateway.stored().is_empty());
    f.gateway.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rt_i_003_only_the_active_run_can_be_cancelled() -> TestResult {
    let f = Fixture::new(vec![Script::new(vec![
        Scripted::Text("partial".into()),
        Scripted::Delay(Duration::from_secs(20)),
    ])])
    .await?;
    f.gateway.set_bound(true);
    let (shutdown, task) = f.launch()?;
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    f.wait_event("text.delta").await?;
    let run_id = f
        .gateway
        .stored()
        .iter()
        .find_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::RunStarted { run_id },
                ..
            } => Some(run_id.clone()),
            _ => None,
        })
        .ok_or("missing run")?;
    f.gateway.send(ClientFrame::RunCancel { run_id }).await?;
    f.wait_event("run.cancelled").await?;
    assert!(!f.gateway.stored().iter().any(|frame| matches!(
        frame,
        ServerFrame::Event {
            event: Event::RunFailed { .. },
            ..
        }
    )));
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn rt_i_001_history_memory_cap_stops_before_a_partial_run_can_start() -> TestResult {
    // Two events, each a page of its own.
    let event = |seq: u64| ServerFrame::Event {
        seq: Seq::from(seq),
        run_id: None,
        step: None,
        ts: "2000-01-01T00:00:00Z".into(),
        event: Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: "question".repeat(256),
            attachments: vec![],
        },
    };
    let history = vec![event(1), event(2)];

    let f = Fixture::with_history(vec![answer()], history).await?;
    f.gateway.set_bound(true);
    let mut deps = f.deps()?;
    deps.limits.history_page = 1;
    deps.limits.history_page_bytes = 64;
    let refused = async |deps| {
        Runtime::new(deps)?
            .run(tokio_util::sync::CancellationToken::new())
            .await
            .err()
            .ok_or_else(|| Box::<dyn std::error::Error>::from("a history over the limit was taken"))
    };
    let error = refused(deps).await?;
    assert_eq!(
        (error.exit_code(), error.code()),
        (1, ErrorCode::Budget),
        "one page"
    );
    let mut deps = f.deps()?;
    // Room for either of them, not for both.
    deps.limits.history_page = 1;
    deps.limits.history_page_bytes = 3 * 1024;
    deps.limits.history_bytes = 3 * 1024;
    let error = refused(deps).await?;
    // TEST: RT-I-113
    // An exit of its own: the gateway tells the person that this task can't go on, and what to do instead. What the runtime
    // itself writes stays a code that every version reads.
    assert_eq!((error.exit_code(), error.code()), (5, ErrorCode::Budget));
    assert!(f.gateway.model_requests().is_empty());
    assert_eq!(RuntimeError::Limit.code(), ErrorCode::Budget);
    f.gateway.shutdown().await?;
    Ok(())
}

/// The cleanup of a run's processes, which takes until the test lets it go.
struct SlowCleanup {
    held: tokio::sync::watch::Receiver<bool>,
    begun: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
#[async_trait::async_trait]
impl tqa_runtime::ProcessCleanup for SlowCleanup {
    async fn reap(&self) -> Result<(), RuntimeError> {
        let mut held = self.held.clone();
        let begun = *held.borrow();
        self.begun.store(begun, std::sync::atomic::Ordering::SeqCst);
        let let_go = held.wait_for(|held| !held).await;
        let_go.map(|_| ()).map_err(|_| RuntimeError::Worker)
    }
}

/// How many messages the runtime refused as busy.
fn refused(f: &Fixture) -> usize {
    let frames = f.gateway.frames();
    let busy = frames.iter().filter(|frame| {
        matches!(
            frame,
            ServerFrame::Error {
                code: ErrorCode::Busy,
                ..
            }
        )
    });
    busy.count()
}

/// Another Stop for `run`, and proof that the runtime has taken it: the message sent after it is refused.
async fn stopped_again(f: &Fixture, run_id: &tqa_types::RunId) -> TestResult {
    let before = refused(f);
    let run_id = run_id.clone();
    f.gateway.send(ClientFrame::RunCancel { run_id }).await?;
    f.gateway.send(user()).await?;
    wait_for(|| refused(f) > before).await?;
    Ok(())
}

// TEST: RT-I-099
/// The gateway sends a Stop again while the run goes on, so one may come while the first is still being carried out:
/// before the run's end is written, and while its processes are cleaned up after it. Neither changes anything.
#[tokio::test]
async fn rt_i_099_a_stop_sent_again_while_the_run_is_ending_changes_nothing() -> TestResult {
    let slow = Script::new(vec![
        Scripted::Text("partial".into()),
        Scripted::Delay(Duration::from_secs(20)),
    ]);
    let f = Fixture::new(vec![slow, answer()]).await?;
    f.gateway.set_bound(true);
    let (cleaning, held) = tokio::sync::watch::channel(false);
    let begun = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut deps = f.deps()?;
    deps.cleanup = std::sync::Arc::new(SlowCleanup {
        held,
        begun: begun.clone(),
    });
    let append = deps.testing.before_append.clone();
    let runtime = Runtime::new(deps)?;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let token = shutdown.clone();
    let task = tokio::spawn(async move { runtime.run(token).await });
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    f.wait_event("text.delta").await?;
    let run_id = f
        .gateway
        .stored()
        .iter()
        .find_map(|frame| match frame {
            ServerFrame::Event {
                event: Event::RunStarted { run_id },
                ..
            } => Some(run_id.clone()),
            _ => None,
        })
        .ok_or("missing run")?;
    append.pause();
    cleaning.send(true)?;
    f.gateway
        .send(ClientFrame::RunCancel {
            run_id: run_id.clone(),
        })
        .await?;
    append.wait_until_entered().await?;
    stopped_again(&f, &run_id).await?;
    append.resume();
    f.wait_event("run.cancelled").await?;
    wait_for(|| begun.load(std::sync::atomic::Ordering::SeqCst)).await?;
    stopped_again(&f, &run_id).await?;
    cleaning.send(false)?;
    // The next turn runs to its end: no Stop of the first run is left over for it. Until the cleanup is done it is refused.
    let runs = || -> Vec<String> {
        let stored = f.gateway.stored();
        let events = stored.iter().filter_map(|frame| match frame {
            ServerFrame::Event { event, .. } => Some(event_name(event)),
            _ => None,
        });
        events.filter(|name| name.starts_with("run.")).collect()
    };
    while runs().len() < 3 {
        let before = refused(&f);
        f.gateway.send(user()).await?;
        wait_for(|| refused(&f) > before || runs().len() >= 3).await?;
    }
    f.wait_event("run.completed").await?;
    assert_eq!(
        runs(),
        [
            "run.started",
            "run.cancelled",
            "run.started",
            "run.completed"
        ]
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}
