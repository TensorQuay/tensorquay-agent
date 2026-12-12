//! The gateway's runtime task routes (ADR-0042 section 9), for `list_tasks` and `send_to_task`:
//! `<gateway origin>/runtime/tasks…` with the runtime token. The URL is built here from the origin and a validated task
//! id, never from a tool's arguments; the calls go as the channel tools' do (no environment proxy, no redirects, a
//! bounded body, sent again while the gateway restarts, ended promptly when cancelled).
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Method, header::HeaderValue};
use secrecy::{ExposeSecret, SecretString};
use tokio_util::sync::CancellationToken;
use tqa_tools::builtin::{channel::ChannelFailure, tasks::TaskClient};
use tqa_types::{ConversationId, TaskList, TaskMessage, TaskMessageSent};
use url::Url;

use crate::{
    RuntimeError,
    channels::{RETRY_WINDOW, parse, send_retrying},
};

/// A call's deadline.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// The task routes of one gateway, as one run's conversation.
pub struct GatewayTasks {
    client: reqwest::Client,
    origin: Url,
    authorization: HeaderValue,
}

impl GatewayTasks {
    /// A client for `origin` with the run's `token`.
    ///
    /// # Errors
    /// `Configuration` when the token can't be a header or the client can't be built.
    pub fn new(origin: &Url, token: &SecretString) -> Result<Self, RuntimeError> {
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", token.expose_secret()))
            .map_err(|_| RuntimeError::Configuration("task client credential"))?;
        authorization.set_sensitive(true);
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| RuntimeError::Configuration("task client"))?;
        Ok(Self {
            client,
            origin: origin.clone(),
            authorization,
        })
    }

    fn request(&self, method: Method, url: Url) -> reqwest::RequestBuilder {
        self.client
            .request(method, url)
            .header(reqwest::header::AUTHORIZATION, self.authorization.clone())
            .timeout(CALL_TIMEOUT)
    }
}

#[async_trait]
impl TaskClient for GatewayTasks {
    async fn list(
        &self,
        title: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<TaskList, ChannelFailure> {
        let mut url = self.origin.clone();
        url.set_path("/runtime/tasks");
        url.set_query(None);
        if let Some(title) = title {
            url.query_pairs_mut().append_pair("title", title);
        }
        let (_, body) = send_retrying(self.request(Method::GET, url), RETRY_WINDOW, cancel).await?;
        parse(&body)
    }

    async fn send(
        &self,
        task: &str,
        message: &TaskMessage,
        key: &str,
        cancel: &CancellationToken,
    ) -> Result<TaskMessageSent, ChannelFailure> {
        // Only a task id names the path segment.
        let task: ConversationId = task.parse().map_err(|_| {
            ChannelFailure::new(
                "invalid_request",
                "task_id: expected a task's id from list_tasks",
            )
        })?;
        let mut url = self.origin.clone();
        url.set_path(&format!("/runtime/tasks/{task}/messages"));
        url.set_query(None);
        let mut request = self.request(Method::POST, url).json(message);
        if !key.is_empty() {
            request = request.header("idempotency-key", key);
        }
        let (_, body) = send_retrying(request, RETRY_WINDOW, cancel).await?;
        parse(&body)
    }
}
