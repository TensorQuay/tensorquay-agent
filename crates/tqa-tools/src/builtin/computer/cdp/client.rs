//! A `DevTools` protocol client: one WebSocket to the browser's loopback debugging port, each call matched to its answer
//! by id, a bound on every call, and the page's JavaScript dialogs and file choosers, and the order the browser's pages
//! opened in, remembered from their events.
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use super::super::driver::DriverError;

/// The longest one call waits for its answer.
pub const CALL_BOUND: Duration = Duration::from_secs(10);
/// The largest message read from the browser (a large page's accessibility tree).
const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;

/// The name of the world beside a page's own in which [`MEMORY`] runs: the page can neither see nor change it.
pub(super) const WORLD: &str = "tqa-fields";
/// Remembers a document's password fields once their page shows them as text (`memory.js` says how).
const MEMORY: &str = include_str!("memory.js");

type Pending = Arc<StdMutex<HashMap<u64, Waiting>>>;

/// A call waiting for its answer: the session it went to, whether it runs the page's script, and where its answer
/// goes.
struct Waiting {
    session: Option<String>,
    script: bool,
    sender: oneshot::Sender<Result<Value, Unanswered>>,
}

/// Why a call has no result: the browser refused it (or closed), or a dialog opening on its page paused it.
enum Unanswered {
    Refused(String),
    Paused,
}

/// What the pages' events left to remember: the open JavaScript dialogs' messages by session, the sessions of the pages
/// and frames by target id with the one of the page in use, the file input whose chooser the
/// page opened (its backend node id, and whether it takes several files), and the browser's open pages by target id.
#[derive(Default)]
struct Opened {
    dialogs: HashMap<String, String>,
    sessions: HashMap<String, String>,
    used: Option<String>,
    chooser: Option<(i64, bool)>,
    pages: Pages,
}

/// The browser's open pages by target id: those open when the client connected, in no order, and those that opened
/// since, in the order they opened.
#[derive(Clone, Default)]
pub(crate) struct Pages {
    at_connect: Vec<String>,
    opened: Vec<String>,
}

impl Pages {
    /// Where a page stands in the order pages opened, the latest highest: a page open at connect below any that opened
    /// since, and one not in the record yet above them all, since every page there was is in it once the client has
    /// connected.
    #[must_use]
    pub(crate) fn rank(&self, id: &str) -> (u8, usize) {
        if let Some(place) = self.opened.iter().position(|page| page == id) {
            (2, place)
        } else if self.at_connect.iter().any(|page| page == id) {
            (1, 0)
        } else {
            (3, 0)
        }
    }

    fn known(&self, id: &str) -> bool {
        self.at_connect
            .iter()
            .chain(&self.opened)
            .any(|page| page == id)
    }
}

/// A connection to the browser.
pub struct Client {
    outgoing: mpsc::Sender<String>,
    pending: Pending,
    next: Arc<AtomicU64>,
    opened: Arc<StdMutex<Opened>>,
}

impl Client {
    /// Connects to a `ws://127.0.0.1:...` debugging endpoint, and follows the browser's targets so the order its pages
    /// open in is known ([`Self::pages`]). Only loopback is accepted: the browser's port is the sandbox's own.
    ///
    /// # Errors
    /// `Unavailable` for another address or a failed connection; as [`Self::call`] when the browser won't report its
    /// targets.
    pub async fn connect(endpoint: &str) -> Result<Self, DriverError> {
        if !endpoint.starts_with("ws://127.0.0.1:") {
            return Err(DriverError::Unavailable(
                "the browser's endpoint isn't on loopback".into(),
            ));
        }
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let (socket, _) =
            tokio_tungstenite::connect_async_with_config(endpoint, Some(config), false)
                .await
                .map_err(|_| DriverError::Unavailable("couldn't connect to the browser".into()))?;
        let (sink, stream) = socket.split();
        let (outgoing, queue) = mpsc::channel::<String>(64);
        let pending: Pending = Arc::default();
        let opened: Arc<StdMutex<Opened>> = Arc::default();
        let next = Arc::new(AtomicU64::new(1));
        tokio::spawn(write(sink, queue));
        let arrivals = Arrivals {
            outgoing: outgoing.downgrade(),
            next: next.clone(),
        };
        tokio::spawn(read(stream, pending.clone(), opened.clone(), arrivals));
        let client = Self {
            outgoing,
            pending,
            next,
            opened,
        };
        // The browser reports each target it has, then each one that opens or closes: the only record of which page
        // opened last, since Target.getTargets keeps no promised order (Chromium 155 listed a window.open first, and
        // four tabs opened A, B, C, D as A, C, D, B). The targets it has come before its answer and in no order of
        // their own either (D, A, B, C), so they are kept as open at connect, unordered.
        client
            .call("Target.setDiscoverTargets", json!({"discover": true}), None)
            .await?;
        if let Ok(mut opened) = client.opened.lock() {
            let at_connect = std::mem::take(&mut opened.pages.opened);
            opened.pages.at_connect = at_connect;
        }
        // Every page is attached to as it opens, and its frames as they come ([`Arrivals`]), so the memory of its
        // password fields starts with it.
        client
            .call("Target.setAutoAttach", follow("page"), None)
            .await?;
        Ok(client)
    }

    /// The session of a page or of a frame another process holds, attached to it if it isn't yet.
    ///
    /// # Errors
    /// As [`Self::call`]; `Unavailable` when it won't attach.
    pub(crate) async fn session(&self, target: &str) -> Result<String, DriverError> {
        let known = self
            .opened
            .lock()
            .ok()
            .and_then(|opened| opened.sessions.get(target).cloned());
        if let Some(session) = known {
            return Ok(session);
        }
        let arguments = json!({"targetId": target, "flatten": true});
        let attached = self.call("Target.attachToTarget", arguments, None).await?;
        attached["sessionId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| DriverError::Unavailable("the page wouldn't attach".into()))
    }

    /// The page in use from now on: [`Self::dialog`] tells of this one's.
    pub(crate) fn using(&self, session: &str) {
        if let Ok(mut opened) = self.opened.lock() {
            opened.used = Some(session.to_owned());
        }
    }

    /// One call, on the browser (no session) or on an attached page's session.
    ///
    /// # Errors
    /// `Unavailable` when the browser doesn't answer within [`CALL_BOUND`] or has gone; `Failed` at once for a call
    /// that runs the page's script when the page opens a JavaScript dialog meanwhile ([`Self::dialog`] then says it),
    /// since a paused page never answers it; `Failed` with the protocol's own error otherwise.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<Value, DriverError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut request = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            request["sessionId"] = json!(session);
        }
        let (sender, answer) = oneshot::channel();
        let waiting = Waiting {
            session: session.map(str::to_owned),
            script: matches!(method, "Runtime.evaluate" | "Runtime.callFunctionOn"),
            sender,
        };
        self.pending
            .lock()
            .map_err(|_| DriverError::Unavailable("the connection's state is poisoned".into()))?
            .insert(id, waiting);
        if self.outgoing.send(request.to_string()).await.is_err() {
            self.forget(id);
            return Err(DriverError::Unavailable(
                "the browser's connection has closed".into(),
            ));
        }
        match tokio::time::timeout(CALL_BOUND, answer).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(Unanswered::Paused))) => Err(DriverError::Failed(format!(
                "a dialog opened while the page ran {method}"
            ))),
            Ok(Ok(Err(Unanswered::Refused(message)))) => {
                Err(DriverError::Failed(protocol_reason(method, &message)))
            }
            Ok(Err(_)) => Err(DriverError::Unavailable(
                "the browser's connection has closed".into(),
            )),
            Err(_) => {
                self.forget(id);
                Err(DriverError::Unavailable(format!(
                    "the browser didn't answer {method} in time"
                )))
            }
        }
    }

    /// The open JavaScript dialog's message, if the page in use has one open.
    #[must_use]
    pub fn dialog(&self) -> Option<String> {
        self.opened
            .lock()
            .ok()
            .and_then(|opened| opened.dialogs.get(opened.used.as_ref()?).cloned())
    }

    /// The browser's open pages by target id: those open at connect, and those that opened since in their order.
    #[must_use]
    pub(crate) fn pages(&self) -> Pages {
        self.opened
            .lock()
            .map(|opened| opened.pages.clone())
            .unwrap_or_default()
    }

    /// The file input whose chooser the page opened since the last call, taken: its backend node id and whether it
    /// takes several files.
    #[must_use]
    pub fn take_chooser(&self) -> Option<(i64, bool)> {
        self.opened
            .lock()
            .ok()
            .and_then(|mut opened| opened.chooser.take())
    }

    fn forget(&self, id: u64) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&id);
        }
    }
}

type Sink = futures::stream::SplitSink<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    Message,
>;
type Stream = futures::stream::SplitStream<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

/// Sends the queued calls in order; when the client is gone, closes the socket so the browser's side ends too.
async fn write(mut sink: Sink, mut queue: mpsc::Receiver<String>) {
    while let Some(text) = queue.recv().await {
        if sink.send(Message::text(text)).await.is_err() {
            return;
        }
    }
    let _ = sink.close().await;
}

/// Routes every answer and event; when the browser goes, every call still waiting fails at once, not at its bound.
async fn read(
    mut stream: Stream,
    pending: Pending,
    opened: Arc<StdMutex<Opened>>,
    arrivals: Arrivals,
) {
    while let Some(Ok(message)) = stream.next().await {
        let Message::Text(text) = message else {
            continue;
        };
        if let Ok(value) = serde_json::from_str::<Value>(text.as_str()) {
            arrivals.greet(&opened, &value).await;
            route(&pending, &opened, &value);
        }
    }
    let waiting: Vec<_> = pending
        .lock()
        .map(|mut waiting| waiting.drain().collect())
        .unwrap_or_default();
    for (_, waiting) in waiting {
        let _ = waiting.sender.send(Err(Unanswered::Refused(
            "the browser closed its connection".into(),
        )));
    }
}

/// The arguments to attach to every target of a kind that opens, without holding it up.
fn follow(kind: &str) -> Value {
    json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true, "filter": [{"type": kind}]})
}

/// What is sent to each page and frame the browser reports attached, by the reading side, which has no caller to
/// answer: its frames are followed too, and the memory of its password fields starts. It holds no sender, so the
/// connection still ends with its client.
struct Arrivals {
    outgoing: mpsc::WeakSender<String>,
    next: Arc<AtomicU64>,
}

impl Arrivals {
    async fn greet(&self, opened: &StdMutex<Opened>, value: &Value) {
        let params = &value["params"];
        let (Some(session), Some(target)) = (
            params["sessionId"].as_str(),
            params["targetInfo"]["targetId"].as_str(),
        ) else {
            return;
        };
        if value["method"] != "Target.attachedToTarget" {
            return;
        }
        // Its first session keeps the memory; a second one to the same target would start another.
        let first = opened.lock().is_ok_and(|mut opened| {
            let known = opened.sessions.contains_key(target);
            opened
                .sessions
                .entry(target.to_owned())
                .or_insert_with(|| session.to_owned());
            !known
        });
        let Some(outgoing) = self.outgoing.upgrade().filter(|_| first) else {
            return;
        };
        let memory = json!({"source": MEMORY, "worldName": WORLD, "runImmediately": true});
        for (method, params) in [
            ("Page.enable", json!({})),
            ("Page.addScriptToEvaluateOnNewDocument", memory),
            ("Target.setAutoAttach", follow("iframe")),
        ] {
            let id = self.next.fetch_add(1, Ordering::Relaxed);
            let request =
                json!({"id": id, "method": method, "params": params, "sessionId": session});
            if outgoing.send(request.to_string()).await.is_err() {
                return;
            }
        }
    }
}

/// An answer to its call, or an event: a dialog opening or closing, a file chooser opening, or a page opening or
/// closing.
fn route(pending: &Pending, opened: &StdMutex<Opened>, value: &Value) {
    if let Some(id) = value["id"].as_u64() {
        let waiting = pending
            .lock()
            .ok()
            .and_then(|mut pending| pending.remove(&id));
        if let Some(waiting) = waiting {
            let answer = match value.get("error") {
                Some(error) => Err(Unanswered::Refused(
                    error["message"].as_str().unwrap_or("error").to_owned(),
                )),
                None => Ok(value["result"].clone()),
            };
            let _ = waiting.sender.send(answer);
        }
        return;
    }
    remember(opened, value);
    if value["method"] == "Page.javascriptDialogOpening" {
        // The page is paused until the dialog is answered, and a script call sent to it before its event came would
        // wait out its bound (c17's integration, RT-I-046): each ends now, after the dialog is remembered.
        let paused: Vec<Waiting> = pending
            .lock()
            .map(|mut pending| {
                let ids: Vec<u64> = pending
                    .iter()
                    .filter(|(_, waiting)| {
                        waiting.script && waiting.session.as_deref() == value["sessionId"].as_str()
                    })
                    .map(|(id, _)| *id)
                    .collect();
                ids.iter().filter_map(|id| pending.remove(id)).collect()
            })
            .unwrap_or_default();
        for waiting in paused {
            let _ = waiting.sender.send(Err(Unanswered::Paused));
        }
    }
}

/// What an event leaves to remember.
fn remember(opened: &StdMutex<Opened>, value: &Value) {
    let Ok(mut opened) = opened.lock() else {
        return;
    };
    let params = &value["params"];
    let session = value["sessionId"].as_str().unwrap_or_default().to_owned();
    match value["method"].as_str() {
        Some("Page.javascriptDialogOpening") => {
            let message = params["message"].as_str().unwrap_or("").to_owned();
            opened.dialogs.insert(session, message);
        }
        Some("Page.javascriptDialogClosed") => {
            opened.dialogs.remove(&session);
        }
        Some("Target.detachedFromTarget") => {
            let gone = params["sessionId"].as_str().unwrap_or_default();
            opened.sessions.retain(|_, session| session != gone);
            opened.dialogs.remove(gone);
        }
        Some("Page.fileChooserOpened") => {
            opened.chooser = params["backendNodeId"]
                .as_i64()
                .map(|node| (node, params["mode"] == "selectMultiple"));
        }
        Some("Target.targetCreated") if params["targetInfo"]["type"] == "page" => {
            if let Some(id) = params["targetInfo"]["targetId"].as_str()
                && !opened.pages.known(id)
            {
                opened.pages.opened.push(id.to_owned());
            }
        }
        Some("Target.targetDestroyed") => {
            let pages = &mut opened.pages;
            pages
                .at_connect
                .retain(|page| params["targetId"] != page.as_str());
            pages
                .opened
                .retain(|page| params["targetId"] != page.as_str());
        }
        _ => {}
    }
}

/// The protocol's error as a reason with no page text: the method and a short, fixed-shape message.
fn protocol_reason(method: &str, message: &str) -> String {
    let short: String = message.chars().take(120).collect();
    format!("the browser refused {method}: {short}")
}
