//! CORE-E-091 to CORE-E-098, CORE-U-121: a busy model server (429, 503, 529, or an overload inside the stream) is waited
//! for, about two minutes in all (found on 1 Jan 2027: one that was busy for half a minute ended a run after 5 s).
mod support;
use std::{error::Error, sync::Arc, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RouteProvider, RunOutcome, Runner};
use tqa_llm::{LlmError, Registry};
use tqa_testkit::{FakeProvider, FixedJitter, ProviderReply};
use tqa_tools::ToolRegistry;
use tqa_types::{ErrorCode, Event, RouteSnapshot};

fn failing(error: LlmError) -> ProviderReply {
    ProviderReply {
        delay: Duration::ZERO,
        result: Err(error),
    }
}
fn limited(retry_after: Option<u64>, code: Option<&str>) -> ProviderReply {
    failing(LlmError::RateLimited {
        retry_after: retry_after.map(Duration::from_secs),
        message: Some("The server is busy.".into()),
        code: code.map(Into::into),
    })
}
fn overloaded() -> ProviderReply {
    failing(LlmError::Unavailable {
        retry_after: None,
        message: None,
    })
}
fn many(reply: fn() -> ProviderReply, count: usize) -> Vec<ProviderReply> {
    (0..count).map(|_| reply()).collect()
}
fn busy() -> ProviderReply {
    limited(None, None)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Completed,
    Failed(ErrorCode),
    Other,
}
const GAVE_UP: End = End::Failed(ErrorCode::ProviderError);

/// What a run did: how it ended, its requests, each announced wait in ms with its reason, and its failure's reason.
#[derive(Debug, PartialEq)]
struct Did {
    end: End,
    requests: usize,
    waits: Vec<(u64, String)>,
    failed: Option<String>,
}
impl Did {
    fn seconds(&self) -> Vec<u64> {
        self.waits.iter().map(|(ms, _)| ms / 1000).collect()
    }
}

async fn run(h: Harness, cancel: CancellationToken) -> Result<Did, Box<dyn Error>> {
    let (provider, sink, clock) = (h.provider.clone(), h.sink.clone(), h.clock.clone());
    // Boxed: the run's future is past clippy's large-future bound.
    let end = drive(
        Box::pin(Runner::new(h.deps)?.run(&[], Some(turn()), cancel, CancellationToken::new())),
        &clock,
    )
    .await??;
    let events = sink.events();
    let (end, failed) = match end {
        RunOutcome::Completed => (End::Completed, None),
        RunOutcome::Failed { code, reason } => (End::Failed(code), Some(reason)),
        _ => (End::Other, None),
    };
    Ok(Did {
        end,
        requests: provider.requests().len(),
        waits: events
            .iter()
            .filter_map(|event| match event {
                Event::ProviderRetry {
                    delay_ms, reason, ..
                } => Some((*delay_ms, reason.clone())),
                _ => None,
            })
            .collect(),
        failed,
    })
}
async fn played(script: Vec<ProviderReply>) -> Result<Did, Box<dyn Error>> {
    run(
        Harness::new(script, ToolRegistry::new())?,
        CancellationToken::new(),
    )
    .await
}
// TEST: CORE-E-091
#[tokio::test]
async fn core_e_091_a_server_busy_for_half_a_minute_is_waited_for() -> TestResult {
    for reply in [
        busy as fn() -> ProviderReply,
        overloaded,
        || http(503),
        || http(529),
        || http(429),
    ] {
        let mut script = many(reply, 3);
        script.push(answer());
        let did = played(script).await?;
        assert_eq!(did.end, End::Completed, "{did:?}");
        assert_eq!((did.requests, did.seconds()), (4, vec![5, 15, 30]));
    }
    // A server's failure of another kind keeps its three short tries.
    let did = played(many(|| http(500), 3)).await?;
    assert_eq!((did.end, did.requests), (GAVE_UP, 3));
    Ok(())
}

// TEST: CORE-E-092
#[tokio::test]
async fn core_e_092_a_server_busy_for_ever_ends_the_run_after_two_minutes() -> TestResult {
    let did = played(many(busy, 20)).await?;
    assert_eq!((did.end, did.requests), (GAVE_UP, 5), "{:?}", did.waits);
    assert_eq!(did.seconds(), vec![5, 15, 30, 60]);
    assert_eq!(did.failed.as_deref(), Some("rate_limited"));
    // A server that always says one second is believed once; then it is given the time a silent one is.
    let did = played(many(|| limited(Some(1), None), 20)).await?;
    assert_eq!((did.end, did.requests), (GAVE_UP, 6));
    assert_eq!(did.seconds(), vec![1, 5, 15, 30, 60]);
    Ok(())
}

// TEST: CORE-E-093
#[tokio::test]
async fn core_e_093_a_server_s_own_time_is_kept_and_never_cut_short() -> TestResult {
    let did = played(vec![limited(Some(45), None), answer()]).await?;
    assert_eq!(did.end, End::Completed);
    assert_eq!((did.requests, did.seconds()), (2, vec![45]));
    // Longer than the two minutes: the run ends at once and names the time, instead of asking too early.
    let did = played(vec![limited(Some(600), None), answer()]).await?;
    assert_eq!((did.end, did.requests), (GAVE_UP, 1));
    assert!(did.waits.is_empty());
    assert_eq!(
        did.failed.as_deref(),
        Some("rate_limited: asked to wait 600 s")
    );
    // What is left counts, not the whole: 100 s waited, 30 more don't fit.
    let did = played(vec![
        limited(Some(100), None),
        limited(Some(30), None),
        answer(),
    ])
    .await?;
    assert_eq!((did.end, did.requests), (GAVE_UP, 2));
    assert_eq!(
        did.failed.as_deref(),
        Some("rate_limited: asked to wait 30 s")
    );
    Ok(())
}

/// Both ends of a busy server, as the page gets them: it reads the same file (WEB-U-959), and offers Try again by `failure`.
// TEST: CORE-E-093
#[tokio::test]
async fn core_e_093_both_ends_say_that_the_failure_may_pass() -> TestResult {
    let told: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/busy-ends.json"))?;
    let scripts = [vec![limited(Some(600), None)], many(busy, 5)];
    assert_eq!(told.len(), scripts.len());
    for (script, told) in scripts.into_iter().zip(told) {
        let h = Harness::new(script, ToolRegistry::new())?;
        let sink = h.sink.clone();
        run(h, CancellationToken::new()).await?;
        let mut last = serde_json::to_value(sink.events().last().ok_or("no event")?)?;
        last.as_object_mut().ok_or("no object")?.remove("run_id");
        assert_eq!(last, told);
    }
    Ok(())
}

// TEST: CORE-E-094
#[tokio::test]
async fn core_e_094_an_empty_account_is_not_waited_for() -> TestResult {
    let did = played(many(|| limited(None, Some("insufficient_quota")), 20)).await?;
    assert_eq!((did.end, did.requests), (GAVE_UP, 3));
    assert!(did.waits.iter().all(|(ms, _)| *ms <= 4000), "{did:?}");
    Ok(())
}

fn with_backup(
    h: &mut Harness,
    script: Vec<ProviderReply>,
) -> Result<Arc<FakeProvider>, Box<dyn Error>> {
    let routes = Registry::from_toml(
        "[[routes]]\nname='backup'\nprotocol='openai_chat'\nbase_url='http://localhost'\nmodel='backup-model'\nauth={kind='none'}\n",
    )?;
    let provider = Arc::new(FakeProvider::new(
        routes.get("backup").ok_or("missing route")?.clone(),
        script,
        Arc::new(h.sleeper.clone()),
    ));
    h.deps.fallback_routes = vec![RouteProvider {
        route: RouteSnapshot {
            name: "backup".into(),
            relay_path: "/relay/r/backup".into(),
            model: "backup-model".into(),
            ..route()
        },
        provider: provider.clone(),
    }];
    Ok(provider)
}

// TEST: CORE-E-095
#[tokio::test]
async fn core_e_095_another_route_is_taken_as_early_as_before() -> TestResult {
    let mut h = Harness::new(many(busy, 20), ToolRegistry::new())?;
    let backup = with_backup(&mut h, vec![answer()])?;
    let did = run(h, CancellationToken::new()).await?;
    assert_eq!((did.end, did.requests), (End::Completed, 3));
    assert!(did.waits.iter().all(|(ms, _)| *ms <= 4000), "{did:?}");
    assert_eq!(backup.requests().len(), 1);
    // The last route of all is waited for: nothing else is left to ask.
    let mut h = Harness::new(many(busy, 20), ToolRegistry::new())?;
    let mut script = many(busy, 3);
    script.push(answer());
    let backup = with_backup(&mut h, script)?;
    let did = run(h, CancellationToken::new()).await?;
    assert_eq!((did.end, did.requests), (End::Completed, 3));
    assert_eq!(backup.requests().len(), 4);
    Ok(())
}

// TEST: CORE-E-096
#[tokio::test]
async fn core_e_096_a_stop_ends_the_wait_at_once() -> TestResult {
    let h = Harness::new(
        vec![limited(Some(100), None), answer()],
        ToolRegistry::new(),
    )?;
    let (provider, sink, clock, sleeper) = (
        h.provider.clone(),
        h.sink.clone(),
        h.clock.clone(),
        h.sleeper.clone(),
    );
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let task = tokio::spawn(async move {
        Runner::new(h.deps)?
            .run(&[], Some(turn()), stop, CancellationToken::new())
            .await
    });
    let wait = Duration::from_secs(100);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !sleeper.pending_durations().contains(&wait) {
            clock.advance(Duration::from_millis(10))?;
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        Ok::<(), std::io::Error>(())
    })
    .await
    .map_err(|_| "the server's own 100 s were never waited")??;
    cancel.cancel();
    let end = tokio::time::timeout(Duration::from_secs(10), task).await???;
    assert_eq!(end, RunOutcome::Cancelled);
    assert_eq!(provider.requests().len(), 1);
    assert!(!sink.types().contains(&"run.failed".to_owned()));
    Ok(())
}

// TEST: CORE-E-097
#[tokio::test]
async fn core_e_097_a_busy_wait_takes_none_of_the_tries_of_a_later_failure() -> TestResult {
    let mut script = many(busy, 3);
    script.extend([http(500), http(500), answer()]);
    let did = played(script).await?;
    assert_eq!(
        (did.end, did.requests),
        (End::Completed, 6),
        "{:?}",
        did.waits
    );
    // The next step has two minutes of its own, and begins with the short wait again.
    let tool = fake("read_file", true, vec![output("one", 0)])?;
    let mut script = many(busy, 3);
    script.push(calls(&[(
        "01J00000000000000000000001",
        "read_file",
        r#"{"path":"a"}"#,
    )]));
    script.extend(many(busy, 4));
    script.push(answer());
    let did = run(
        Harness::new(script, registry(&[tool])?)?,
        CancellationToken::new(),
    )
    .await?;
    assert_eq!(did.end, End::Completed, "{did:?}");
    assert_eq!(did.seconds(), vec![5, 15, 30, 5, 15, 30, 60]);
    // Nor does a failure between them begin the two minutes anew.
    let mut script = many(busy, 3);
    script.push(http(500));
    script.extend(many(busy, 20));
    let did = played(script).await?;
    assert_eq!((did.end, did.requests), (GAVE_UP, 6));
    Ok(())
}

// TEST: CORE-E-098
#[tokio::test]
async fn core_e_098_two_agents_come_back_to_a_busy_server_apart() -> TestResult {
    let mut waits = Vec::new();
    for fraction in [0.1, 0.9] {
        let mut script = many(busy, 3);
        script.push(answer());
        let mut h = Harness::new(script, ToolRegistry::new())?;
        h.deps.jitter = Box::new(FixedJitter::new(fraction)?);
        let did = run(h, CancellationToken::new()).await?;
        assert_eq!(did.end, End::Completed);
        waits.push(did.waits);
    }
    for (first, second) in waits[0].iter().zip(&waits[1]) {
        assert!(second.0 >= first.0 + 1000, "{waits:?}");
    }
    // However the waits fall, they never come to more than two minutes.
    for fraction in [0.0, 0.3, 0.9, 1.0 - f64::EPSILON] {
        let mut h = Harness::new(many(busy, 20), ToolRegistry::new())?;
        h.deps.jitter = Box::new(FixedJitter::new(fraction)?);
        let did = run(h, CancellationToken::new()).await?;
        let waited: u64 = did.waits.iter().map(|(ms, _)| ms).sum();
        assert_eq!((did.end, did.requests), (GAVE_UP, 5));
        assert!((80_000..=120_000).contains(&waited), "{waited} ms");
    }
    Ok(())
}

// TEST: CORE-U-121
#[tokio::test]
async fn core_u_121_the_run_s_own_time_limit_ends_a_busy_wait() -> TestResult {
    let mut h = Harness::new(many(busy, 20), ToolRegistry::new())?;
    h.deps.limits.wall_clock_secs = 30;
    let did = run(h, CancellationToken::new()).await?;
    assert_eq!(did.end, End::Failed(ErrorCode::Budget));
    assert_eq!(did.requests, 3, "{:?}", did.waits);
    Ok(())
}
