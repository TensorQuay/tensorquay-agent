//! The gateway's stored history: one startup load, bounded by the registration watermark rather than a moving gateway
//! tail, and the question whether an event is stored.
use crate::{RuntimeConfig, RuntimeError, RuntimeLimits, history, time::Time};
use secrecy::ExposeSecret as _;
use tokio_util::sync::CancellationToken;
use tqa_types::{Seq, ServerFrame};
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    items: Vec<serde_json::Value>,
    next_after: Option<Seq>,
}
/// The gateway's stored history, read page by page.
pub(crate) struct Pages<'a> {
    client: reqwest::Client,
    config: &'a RuntimeConfig,
    limits: RuntimeLimits,
    time: &'a Time,
    cancel: &'a CancellationToken,
}
impl<'a> Pages<'a> {
    pub fn new(
        config: &'a RuntimeConfig,
        limits: RuntimeLimits,
        time: &'a Time,
        cancel: &'a CancellationToken,
    ) -> Result<Self, RuntimeError> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(limits.io_timeout)
            .build()
            .map_err(|_| RuntimeError::Link)?;
        Ok(Self {
            client,
            config,
            limits,
            time,
            cancel,
        })
    }
    /// At most `limit` events after `after`.
    async fn page(&self, after: Seq, limit: usize) -> Result<Page, RuntimeError> {
        let mut url = self.config.history_url();
        url.query_pairs_mut()
            .append_pair("after", &after.to_string())
            .append_pair("limit", &limit.to_string());
        let request = self
            .client
            .get(url)
            .bearer_auth(self.config.token.expose_secret());
        let response = self
            .time
            .wait(self.limits.io_timeout, self.cancel, request.send())
            .await?
            .map_err(|_| RuntimeError::Link)?;
        if !response.status().is_success() {
            return Err(RuntimeError::Link);
        }
        let body = body(response, self.limits, self.time, self.cancel).await?;
        let page: Page = serde_json::from_slice(&body).map_err(|_| RuntimeError::History)?;
        if page.items.len() > limit {
            return Err(RuntimeError::Limit);
        }
        Ok(page)
    }
    /// Whether the gateway has stored `event`, and so, as it takes them without a gap, every event before it.
    pub async fn stored(&self, event: Seq) -> Result<bool, RuntimeError> {
        let Some(before) = event.previous() else {
            return Ok(false);
        };
        let page = self.page(before, 1).await?;
        let Some(item) = page.items.first() else {
            return Ok(false);
        };
        let frame = parsed(item)?;
        if history::sequence(&frame) == Some(event) {
            Ok(true)
        } else {
            Err(RuntimeError::History)
        }
    }
}
/// An item's frame.
fn parsed(item: &serde_json::Value) -> Result<ServerFrame, RuntimeError> {
    let encoded = serde_json::to_vec(item).map_err(|_| RuntimeError::History)?;
    ServerFrame::parse(&encoded).map_err(|_| RuntimeError::History)
}
pub(crate) async fn load(
    config: &RuntimeConfig,
    watermark: Seq,
    limits: RuntimeLimits,
    time: &Time,
    cancel: &CancellationToken,
) -> Result<Vec<ServerFrame>, RuntimeError> {
    let pages = Pages::new(config, limits, time, cancel)?;
    let mut stored = history::Kept::new();
    let mut after = Seq::ZERO;
    // Request even the empty first page to authenticate the authoritative history boundary.
    loop {
        let page = pages.page(after, limits.history_page).await?;
        let mut page_last = None;
        for value in &page.items {
            let frame = parsed(value)?;
            let sequence = history::sequence(&frame).ok_or(RuntimeError::History)?;
            page_last = Some(sequence);
            if sequence > watermark {
                break;
            }
            history::advance(&mut after, &frame)?;
            // One by one: what the memory doesn't keep leaves it with its page.
            stored.push(frame, limits)?;
        }
        if after == watermark {
            return Ok(stored.take());
        }
        if page_last != Some(after) || page.next_after != Some(after) {
            return Err(RuntimeError::History);
        }
        if page_last.is_none() {
            return Err(RuntimeError::History);
        }
    }
}
async fn body(
    mut response: reqwest::Response,
    limits: RuntimeLimits,
    time: &Time,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, RuntimeError> {
    if response
        .content_length()
        .is_some_and(|length| length > limits.history_page_bytes as u64)
    {
        return Err(RuntimeError::Limit);
    }
    let mut bytes = vec![];
    while let Some(chunk) = time
        .wait(limits.io_timeout, cancel, response.chunk())
        .await?
        .map_err(|_| RuntimeError::Link)?
    {
        if chunk.len() > limits.history_page_bytes.saturating_sub(bytes.len()) {
            return Err(RuntimeError::Limit);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
