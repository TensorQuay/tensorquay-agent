//! The gateway's stored history: one startup load, bounded by the registration watermark rather than a moving gateway
//! tail, and the question whether an event is stored.
use crate::{RuntimeConfig, RuntimeError, RuntimeLimits, history, time::Time};
use secrecy::ExposeSecret as _;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use tqa_types::{Event, HistoryHead, LeftOutPart, Seq, ServerFrame};
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    items: Vec<serde_json::Value>,
    next_after: Option<Seq>,
    /// Only of a first page: every choice of what is left out, and what stands before the first item, in the form named.
    #[serde(default)]
    choices: Vec<Choice>,
    form: Option<u32>,
    head: Option<serde_json::Value>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    seq: Seq,
    parts: Vec<LeftOutPart>,
}
/// Where a first page begins.
#[derive(Clone, Copy, Eq, PartialEq)]
enum First {
    /// With the task's first event.
    Start,
    /// From its last summary on, when the gateway knows what stands before it.
    Summary,
}
/// The gateway's stored history, read page by page.
pub(crate) struct Pages<'a> {
    client: reqwest::Client,
    config: &'a RuntimeConfig,
    limits: RuntimeLimits,
    time: &'a Time,
    cancel: &'a CancellationToken,
    /// The gateway gives pages by their size, and first pages (from revision 19 on).
    sized: bool,
}
impl<'a> Pages<'a> {
    pub fn new(
        config: &'a RuntimeConfig,
        limits: RuntimeLimits,
        time: &'a Time,
        cancel: &'a CancellationToken,
        sized: bool,
    ) -> Result<Self, RuntimeError> {
        Ok(Self {
            sized,
            client: client(limits)?,
            config,
            limits,
            time,
            cancel,
        })
    }
    /// At most `limit` events after `after`.
    async fn page(&self, after: Seq, limit: usize) -> Result<Page, RuntimeError> {
        self.asked(("after", &after.to_string()), limit).await
    }
    /// The next page after `after`, as large as this gateway gives them.
    async fn next(&self, after: Seq) -> Result<Page, RuntimeError> {
        self.page(after, self.most()).await
    }
    fn most(&self) -> usize {
        if self.sized {
            self.limits.history_page_sized
        } else {
            self.limits.history_page
        }
    }
    /// A task's first page; an older gateway knows nothing but its events.
    async fn first(&self, from: First) -> Result<Page, RuntimeError> {
        if !self.sized {
            return self.next(Seq::ZERO).await;
        }
        let from = match from {
            First::Start => "start",
            First::Summary => "summary",
        };
        self.asked(("from", from), self.most()).await
    }
    async fn asked(&self, place: (&str, &str), limit: usize) -> Result<Page, RuntimeError> {
        let mut url = self.config.history_url();
        url.query_pairs_mut()
            .append_pair(place.0, place.1)
            .append_pair("limit", &limit.to_string());
        if self.sized {
            let bytes = self.limits.history_page_size.to_string();
            url.query_pairs_mut().append_pair("bytes", &bytes);
        }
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
    /// Gives `take` every event after `after` through `until`, one by one, `page` first; the last one there was.
    async fn each(
        &self,
        mut page: Page,
        (mut after, until): (Seq, Seq),
        mut take: impl FnMut(ServerFrame) -> Result<(), RuntimeError>,
    ) -> Result<Seq, RuntimeError> {
        loop {
            if page.items.is_empty() {
                return Ok(after);
            }
            let frames = page.items.iter().map(parsed);
            // What came in since isn't asked for.
            let wanted = |frame: &Result<ServerFrame, _>| !matches!(frame, Ok(frame) if history::sequence(frame) > Some(until));
            for frame in frames.take_while(wanted) {
                let frame = frame?;
                history::advance(&mut after, &frame)?;
                take(frame)?;
            }
            if after >= until {
                return Ok(after);
            }
            if page.next_after != Some(after) {
                return Err(RuntimeError::History);
            }
            page = self.next(after).await?;
        }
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
/// How often, and after what, a gateway is asked again that hasn't stored the newest choice yet: about three seconds in all,
/// which a person's message waits at most (RT-I-133).
const CHOICE_WAITS: [Duration; 5] = [
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
    Duration::from_millis(1_500),
];
/// The gateway's stored journal for the task's history file, for as long as the environment lives (CORE-E-051).
pub(crate) struct Stored {
    client: reqwest::Client,
    config: RuntimeConfig,
    limits: RuntimeLimits,
    time: Time,
    cancel: CancellationToken,
    sized: Arc<AtomicBool>,
}
impl Stored {
    pub fn new(
        config: RuntimeConfig,
        limits: RuntimeLimits,
        time: Time,
        cancel: CancellationToken,
        sized: Arc<AtomicBool>,
    ) -> Result<Self, RuntimeError> {
        let client = client(limits)?;
        Ok(Self {
            client,
            config,
            limits,
            time,
            cancel,
            sized,
        })
    }
}
#[async_trait::async_trait]
impl tqa_core::HistorySource for Stored {
    async fn page(&self, after: Seq) -> Result<Vec<ServerFrame>, tqa_core::SinkError> {
        let page = async {
            let page = self.pages().next(after).await?;
            page.items.iter().map(parsed).collect::<Result<_, _>>()
        };
        page.await
            .map_err(|error: RuntimeError| tqa_core::SinkError { code: error.code() })
    }
    async fn choices(
        &self,
        last: Seq,
    ) -> Result<Option<Vec<tqa_core::Choice>>, tqa_core::SinkError> {
        let pages = self.pages();
        if !pages.sized {
            return Ok(None);
        }
        let mut waits = CHOICE_WAITS.iter();
        loop {
            let page = pages.asked(("from", "start"), 1).await;
            let page = page.map_err(|error| tqa_core::SinkError { code: error.code() })?;
            let known = page.choices.into_iter().filter(|choice| choice.seq <= last);
            let known: Vec<tqa_core::Choice> =
                known.map(|choice| (choice.seq, choice.parts)).collect();
            // Right after going back the runtime has the choice before the gateway has stored it.
            let stored = known.last().is_some_and(|(seq, _)| *seq == last);
            let Some(wait) = waits.next().filter(|_| !stored) else {
                return Ok(Some(known));
            };
            tokio::select! { biased;
                () = self.cancel.cancelled() => return Ok(Some(known)),
                () = self.time.sleeper.sleep(*wait) => {}
            }
        }
    }
}
impl Stored {
    fn pages(&self) -> Pages<'_> {
        Pages {
            client: self.client.clone(),
            config: &self.config,
            limits: self.limits,
            time: &self.time,
            cancel: &self.cancel,
            sized: self.sized.load(Ordering::Relaxed),
        }
    }
}
fn client(limits: RuntimeLimits) -> Result<reqwest::Client, RuntimeError> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(limits.io_timeout)
        .build()
        .map_err(|_| RuntimeError::Link)
}
/// An item's frame.
fn parsed(item: &serde_json::Value) -> Result<ServerFrame, RuntimeError> {
    let encoded = serde_json::to_vec(item).map_err(|_| RuntimeError::History)?;
    ServerFrame::parse(&encoded).map_err(|_| RuntimeError::History)
}
/// Loads the task's history through `watermark`, as the memory keeps it. A gateway that knows what stands before the last summary
/// gives the task from there on; what it said is held against what follows, and if that doesn't fit, or the choice of what is
/// left out needs more, the whole is read, once.
pub(crate) async fn load(pages: &Pages<'_>, watermark: Seq) -> Result<history::Kept, RuntimeError> {
    // Request even the empty first page to authenticate the authoritative history boundary.
    let mut first = pages.first(First::Summary).await?;
    if let Some(head) = first.head.take() {
        match from_head(pages, (first, head), watermark).await {
            Ok(Some(kept)) => return Ok(kept),
            Ok(None) | Err(RuntimeError::History | RuntimeError::Frame) => {
                tracing::warn!(
                    "the task's history didn't fit what the gateway keeps before it; the whole is loaded"
                );
            }
            // The gateway away, or a task too large: asking for more doesn't help.
            Err(error) => return Err(error),
        }
        first = pages.first(First::Start).await?;
    }
    let mut kept = keeper(pages, &first, watermark);
    let read = pages
        .each(first, (Seq::ZERO, watermark), |frame| {
            kept.push(frame, pages.limits)
        })
        .await?;
    if read != watermark {
        return Err(RuntimeError::History);
    }
    kept.loaded()
}
/// A gateway that gives every choice makes one reading enough; of an older one they are found while it is read.
fn keeper(pages: &Pages<'_>, first: &Page, watermark: Seq) -> history::Kept {
    if !pages.sized {
        return history::Kept::new();
    }
    let known = first
        .choices
        .iter()
        .filter(|choice| choice.seq <= watermark);
    history::Kept::for_choices(known.map(|choice| choice.parts.clone()).collect())
}
/// The history behind the head that the gateway gave with its first page. None when the two don't fit, or when the head is of
/// another form.
async fn from_head(
    pages: &Pages<'_>,
    (first, head): (Page, serde_json::Value),
    watermark: Seq,
) -> Result<Option<history::Kept>, RuntimeError> {
    if first.form != Some(tqa_types::HISTORY_HEAD_FORM) {
        return Ok(None);
    }
    let head: HistoryHead = serde_json::from_value(head).map_err(|_| RuntimeError::History)?;
    let mut kept = keeper(pages, &first, watermark);
    let before = head.begin.previous().ok_or(RuntimeError::History)?;
    let item = first.items.first().ok_or(RuntimeError::History)?;
    let ServerFrame::Event { ts, .. } = parsed(item)? else {
        return Ok(None);
    };
    let framed = ServerFrame::Event {
        seq: before,
        run_id: None,
        step: None,
        ts,
        event: Event::HistoryHead(Box::new(head)),
    };
    kept.push(framed, pages.limits)?;
    let read = pages
        .each(first, (before, watermark), |frame| {
            kept.push(frame, pages.limits)
        })
        .await?;
    if read != watermark {
        return Ok(None);
    }
    let kept = kept.loaded()?;
    Ok(kept.is_whole()?.then_some(kept))
}

/// Loads the history a second time, when the last choice in `memory` needs what it let go of. Which summaries count, and what may
/// be put away while it is read, hangs on every choice in the journal: a gateway from revision 19 on gives them first, of an
/// older one the journal is read for them. No more is held than by the first loading. What the gateway hasn't stored yet
/// stands in `memory`, as it is newer than anything that was let go.
pub(crate) async fn load_again(
    pages: &Pages<'_>,
    memory: &[ServerFrame],
) -> Result<history::Kept, RuntimeError> {
    let last = memory.last().and_then(history::sequence);
    let last = last.ok_or(RuntimeError::History)?;
    let mut first = pages.first(First::Start).await?;
    let mut choices: Vec<(Seq, Vec<LeftOutPart>)> = Vec::new();
    if pages.sized {
        let known = std::mem::take(&mut first.choices).into_iter();
        choices.extend(known.map(|choice| (choice.seq, choice.parts)));
    } else {
        let read = pages.each(first, (Seq::ZERO, last), |frame| {
            choices.extend(choice(&frame));
            Ok(())
        });
        read.await?;
        first = pages.first(First::Start).await?;
    }
    // Those that aren't stored yet, or came in between the two questions.
    let known = choices.last().map_or(Seq::ZERO, |(seq, _)| *seq);
    let unsent = memory.iter().filter_map(choice);
    choices.extend(unsent.filter(|(seq, _)| *seq > known));
    let choices = choices.into_iter().filter(|(seq, _)| *seq <= last);
    let mut kept = history::Kept::for_choices(choices.map(|(_, parts)| parts).collect());
    let mut read = pages
        .each(first, (Seq::ZERO, last), |frame| {
            kept.push(frame, pages.limits)
        })
        .await?;
    // A part that is put away and reaches over the last stored event isn't among them, and then the end isn't reached: the run
    // ends with words, and the next message asks again, when the gateway has stored it.
    let stored = read;
    for frame in memory
        .iter()
        .filter(|frame| tqa_context::first_sequence(frame) > Some(stored))
    {
        history::advance(&mut read, frame)?;
        kept.push(frame.clone(), pages.limits)?;
    }
    if read != last {
        return Err(RuntimeError::History);
    }
    kept.loaded()
}
fn choice(frame: &ServerFrame) -> Option<(Seq, Vec<LeftOutPart>)> {
    match frame {
        ServerFrame::Event {
            seq,
            event: Event::HistoryLeftOut { parts },
            ..
        } => Some((*seq, parts.clone())),
        _ => None,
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
