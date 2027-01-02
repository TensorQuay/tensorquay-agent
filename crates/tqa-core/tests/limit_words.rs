//! CORE-U-104: the provider's words on a rate limit or an outage reach `provider.retry` and `run.failed`, and change
//! nothing else: the same requests, waits, attempts, reasons, fallback and end as without them.
mod support;
use std::{error::Error, sync::Arc, time::Duration};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RouteProvider, Runner};
use tqa_llm::{LlmError, Registry};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_tools::ToolRegistry;
use tqa_types::{Event, RouteSnapshot};

const WORDS: &str = "Rate limit reached: try again in 20s";
type Fault = fn(Option<Duration>, Option<String>) -> LlmError;

fn limited(retry_after: Option<Duration>, message: Option<String>) -> LlmError {
    LlmError::RateLimited {
        code: None,
        retry_after,
        message,
    }
}
fn away(retry_after: Option<Duration>, message: Option<String>) -> LlmError {
    LlmError::Unavailable {
        retry_after,
        message,
    }
}

/// What a run did, and the words its retries and its end carried.
#[derive(Debug, PartialEq)]
struct Told {
    did: Vec<String>,
    requests: (usize, usize),
    end: String,
}

async fn run(
    fault: Fault,
    wait: Option<u64>,
    words: Option<&str>,
    fallback: bool,
) -> Result<(Told, Vec<Option<String>>), Box<dyn Error>> {
    let script = (0..6)
        .map(|_| ProviderReply {
            delay: Duration::ZERO,
            result: Err(fault(wait.map(Duration::from_secs), words.map(Into::into))),
        })
        .collect();
    let mut h = Harness::new(script, ToolRegistry::new())?;
    let routes = Registry::from_toml(
        "[[routes]]\nname='backup'\nprotocol='openai_chat'\nbase_url='http://localhost'\nmodel='backup-model'\nauth={kind='none'}\n",
    )?;
    let backup = Arc::new(FakeProvider::new(
        routes.get("backup").ok_or("missing route")?.clone(),
        vec![answer()],
        Arc::new(h.sleeper.clone()),
    ));
    if fallback {
        h.deps.fallback_routes = vec![RouteProvider {
            route: RouteSnapshot {
                name: "backup".into(),
                relay_path: "/relay/r/backup".into(),
                model: "backup-model".into(),
                ..route()
            },
            provider: backup.clone(),
        }];
    }
    let (primary, sink) = (h.provider.clone(), h.sink.clone());
    let runner = Runner::new(h.deps)?;
    let end = drive(
        runner.run(
            &[],
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        ),
        &h.clock,
    )
    .await??;
    let (mut did, mut said) = (Vec::new(), Vec::new());
    for event in sink.events() {
        match event {
            Event::ProviderRetry {
                attempt,
                delay_ms,
                reason,
                provider_message,
                ..
            } => {
                did.push(format!("retry {attempt} after {delay_ms} ms: {reason}"));
                said.push(provider_message);
            }
            Event::RouteFallback { from, to, reason } => {
                did.push(format!("{from} to {to}: {reason}"));
            }
            Event::RunFailed {
                code,
                reason,
                provider_message,
                ..
            } => {
                did.push(format!("failed {code:?}: {reason}"));
                said.push(provider_message);
            }
            _ => {}
        }
    }
    let told = Told {
        did,
        requests: (primary.requests().len(), backup.requests().len()),
        end: format!("{end:?}"),
    };
    Ok((told, said))
}

#[tokio::test]
async fn core_u_104_a_limits_words_are_told_and_change_nothing_else() -> TestResult {
    for (fault, code) in [
        (limited as Fault, "rate_limited"),
        (away as Fault, "unavailable"),
    ] {
        for (wait, fallback) in [None, Some(5), Some(90)]
            .into_iter()
            .flat_map(|wait| [(wait, false), (wait, true)])
        {
            let (with, said) = Box::pin(run(fault, wait, Some(WORDS), fallback)).await?;
            let (without, silent) = Box::pin(run(fault, wait, None, fallback)).await?;
            assert_eq!(with, without, "{code}, wait {wait:?}, fallback {fallback}");
            assert!(silent.iter().all(Option::is_none), "{silent:?}");
            assert!(
                said.iter().all(|words| words.as_deref() == Some(WORDS)),
                "{said:?}"
            );
            // Without a fallback: each wait for the busy server and the end (CORE-E-092, CORE-E-093).
            let (told, end) = match wait {
                None => (5, code.to_owned()),
                Some(90) => (2, format!("{code}: asked to wait 90 s")),
                Some(_) => (6, code.to_owned()),
            };
            let as_told = said.len() == told && with.did[told - 1].ends_with(&end);
            assert!(fallback || as_told, "{:?}", with.did);
        }
    }
    Ok(())
}
