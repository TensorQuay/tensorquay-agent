//! A gateway for the team tools that answers from fixed values, and what they are offered as (`team_tools.rs`).
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use tqa_tools::Tool;
use tqa_tools::builtin::team::{ReadAnswer, TeamClient, TeamFailure};

/// A gateway that answers from fixed values and records what it was sent.
#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) start: Value,
    pub(crate) post: Option<Result<Value, TeamFailure>>,
    pub(crate) done: Option<TeamFailure>,
    pub(crate) transcript: Value,
    pub(crate) read: Value,
    pub(crate) sent: Mutex<Vec<(String, Value)>>,
}

#[async_trait]
impl TeamClient for Fake {
    async fn start(
        &self,
        body: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        self.sent
            .lock()
            .map_err(|_| TeamFailure::new("lock", "lock"))?
            .push(("start".into(), body.clone()));
        Ok(self.start.clone())
    }
    async fn post(
        &self,
        body: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        self.sent
            .lock()
            .map_err(|_| TeamFailure::new("lock", "lock"))?
            .push(("post".into(), body.clone()));
        self.post.clone().unwrap_or_else(|| Ok(json!({"seq": 7})))
    }
    async fn take_files(
        &self,
        body: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        self.sent
            .lock()
            .map_err(|_| TeamFailure::new("lock", "lock"))?
            .push(("files".into(), body.clone()));
        Ok(self.start.clone())
    }
    async fn done(
        &self,
        body: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        self.sent
            .lock()
            .map_err(|_| TeamFailure::new("lock", "lock"))?
            .push(("done".into(), body.clone()));
        self.done
            .clone()
            .map_or_else(|| Ok(json!({"team": {"state": "stopping"}})), Err)
    }
    async fn stop_member(
        &self,
        name: &str,
        body: &Value,
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        self.sent
            .lock()
            .map_err(|_| TeamFailure::new("lock", "lock"))?
            .push((format!("stop {name}"), body.clone()));
        Ok(json!({"member": {"name": name, "state": "stopped"}}))
    }
    async fn transcript(
        &self,
        name: &str,
        (since, limit): (Option<u64>, Option<u32>),
        _: &str,
        _: &CancellationToken,
    ) -> Result<Value, TeamFailure> {
        self.sent
            .lock()
            .map_err(|_| TeamFailure::new("lock", "lock"))?
            .push((
                format!("transcript {name}"),
                json!({"since": since, "limit": limit}),
            ));
        Ok(self.transcript.clone())
    }
    async fn read(
        &self,
        (limit, wait): (Option<u32>, Option<u32>),
        _: (&str, &str),
        _: &CancellationToken,
    ) -> Result<ReadAnswer, TeamFailure> {
        self.sent
            .lock()
            .map_err(|_| TeamFailure::new("lock", "lock"))?
            .push(("read".into(), json!({"limit": limit, "wait": wait})));
        Ok(self.read.clone())
    }
}

pub(crate) fn offered(tools: &[Arc<dyn Tool>]) -> Vec<String> {
    let mut names: Vec<String> = tools
        .iter()
        .filter(|tool| tool.offered())
        .map(|tool| tool.spec().name.as_str().to_owned())
        .collect();
    names.sort();
    names
}

pub(crate) fn named<'a>(
    tools: &'a [Arc<dyn Tool>],
    name: &str,
) -> Result<&'a Arc<dyn Tool>, String> {
    tools
        .iter()
        .find(|tool| tool.spec().name.as_str() == name)
        .ok_or_else(|| format!("no {name}"))
}
