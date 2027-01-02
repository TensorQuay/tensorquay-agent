//! Scripted runtime gateway with bound-token authentication and an authoritative in-memory journal.
mod http;
mod path;
mod socket;
use crate::{FakeModelServer, RecordedRequest, Script};
use axum::{
    Router,
    extract::ws::Message,
    middleware::from_fn_with_state,
    routing::{get, post},
};
use std::{
    collections::VecDeque,
    io,
    net::Ipv4Addr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Notify, mpsc},
    task::JoinHandle,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tqa_types::{ClientFrame, Seq, ServerFrame, Sleeper};

/// How long a test waits for the runtime to register, send or finish; scaled for loaded coverage runs.
pub(super) fn deadline() -> Duration {
    crate::deadline::scaled(Duration::from_secs(5))
}
const MAX_FRAMES: usize = 16_384;
const MAX_REPLAY_FRAMES: usize = 131_072;
const MAX_BYTES: usize = 64 * 1024 * 1024;

/// Explicit scripts, credential and authoritative starting state for the fake gateway.
pub struct FakeGatewayOptions {
    /// Test-only credential, never recorded in observations or diagnostics.
    pub token: String,
    /// Valid session.config; its watermark is filled from the authoritative history on registration.
    pub session: ClientFrame,
    /// Initial gateway history; gaps can deliberately test runtime rejection.
    pub history: Vec<ServerFrame>,
    /// FIFO model responses served through the relay endpoint.
    pub scripts: Vec<Script>,
    /// Clock-driven model delays.
    pub sleeper: Arc<dyn Sleeper>,
}
/// An observed gateway request without credential material or received payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayRequest {
    /// Request path, without query values.
    pub path: String,
    /// Whether its bearer matched the configured test credential.
    pub authenticated: bool,
    /// The protocol revision header, when present and at most 16 bytes of text.
    pub protocol_revision: Option<String>,
}
/// One `POST /runtime/tasks/{id}/messages` the fake took (ADR-0042).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskSend {
    /// The target's id, as the path named it.
    pub task: String,
    /// The `Idempotency-Key`, when sent.
    pub key: Option<String>,
    /// The request body.
    pub body: serde_json::Value,
    /// Whether its bearer matched the configured test credential.
    pub authenticated: bool,
}
/// What the fake's `GET /runtime/teams/role` does.
#[derive(Clone)]
enum RoleRoute {
    /// 404, as a gateway without the team routes.
    Absent,
    /// Answers this role, with this reason when there is one.
    Role(String, Option<String>),
    /// Never answers.
    Hangs,
}

struct Data {
    bound: bool,
    link_available: bool,
    frame_limit: usize,
    session: ClientFrame,
    stored: Vec<ServerFrame>,
    /// What it says stands before a task's last summary: the form, where that begins, the head.
    history_head: Option<(u32, Seq, serde_json::Value)>,
    frames: Vec<ServerFrame>,
    requests: Vec<GatewayRequest>,
    first: VecDeque<String>,
    registrations: usize,
    closes: usize,
    /// What goes to the current socket, sent verbatim: serialized actions, and pings.
    actions: Option<mpsc::Sender<Message>>,
    connection: Option<CancellationToken>,
    /// Cancelled when the current socket goes silent for good (`go_silent`).
    quiet: CancellationToken,
    deaf: CancellationToken,
    /// The runtime's own pings read so far.
    pings: usize,
    bytes: usize,
    persist: bool,
    /// The conversation's channel memberships, or `None` for a gateway without the channel routes (404).
    channels: Option<Vec<serde_json::Value>>,
    team_role: RoleRoute,
    /// What a lead's start of a helper and its read of the team's messages answer; `None` answers 404.
    team_answers: Option<(serde_json::Value, serde_json::Value)>,
    /// The person's tasks `GET /runtime/tasks` lists, or `None` for a gateway without the task routes (404).
    tasks: Option<Vec<serde_json::Value>>,
    /// The task messages taken, in order.
    task_sends: Vec<TaskSend>,
    /// While set, a task message is refused `429 task_messages_limit` with this `Retry-After` in seconds.
    task_messages_limit: Option<u64>,
    /// The answers `POST /relay/d/{engine}/v1/{point}` gives in order; with none left it answers 503.
    decisions: VecDeque<tqa_types::decision_v1::Response>,
    /// While the store is stalled, the runtime's frames read meanwhile, unrecorded and in order (`set_store_stalled`).
    stalled: Option<Vec<Vec<u8>>>,
}
struct Shared {
    data: Mutex<Data>,
    /// `GET /runtime/history` answers 503 while a test holds the store away.
    history_away: std::sync::atomic::AtomicBool,
    /// So many answers don't know the newest choice of what is left out yet.
    choice_late: std::sync::atomic::AtomicUsize,
    /// It isn't answered at all while a test holds it.
    history_held: tokio::sync::watch::Sender<bool>,
    /// Holds the gateway's reply to the runtime's Close, to observe whether the runtime waits for it.
    hold_close: std::sync::atomic::AtomicBool,
    bearer: String,
    model_origin: String,
    client: reqwest::Client,
    cancel: CancellationToken,
    changed: Notify,
    connections: TaskTracker,
    /// The runtime's network path: cancelled while a test holds it down (`set_path_down`, TK-U-028).
    path: Mutex<CancellationToken>,
}
/// Owned loopback gateway. Tokens initially await binding; observations are bounded and credential-free.
pub struct FakeGateway {
    origin: String,
    shared: Arc<Shared>,
    model: Option<FakeModelServer>,
    task: Option<JoinHandle<io::Result<()>>>,
}
impl FakeGateway {
    /// Starts bounded link/history endpoints and a streaming relay over the existing fake model server.
    ///
    /// # Errors
    /// Rejects invalid session input, oversized fixtures and listener/client construction failures.
    pub async fn start(options: FakeGatewayOptions) -> io::Result<Self> {
        Self::start_on(options, Ipv4Addr::LOCALHOST).await
    }
    /// Binds a declared test interface, for a container reaching a host-side fake gateway.
    ///
    /// # Errors
    /// Has the same bounded fixture and listener checks as `start`.
    pub async fn start_on(options: FakeGatewayOptions, address: Ipv4Addr) -> io::Result<Self> {
        if !matches!(&options.session, ClientFrame::SessionConfig { .. })
            || options.token.is_empty()
            || options.token.len() > 4096
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid fake gateway settings",
            ));
        }
        ClientFrame::parse(&serde_json::to_vec(&options.session)?).map_err(io::Error::other)?;
        let bytes = serde_json::to_vec(&options.history)?.len();
        if options.history.len() > MAX_FRAMES || bytes > MAX_BYTES {
            return Err(io::Error::other("fake history limit"));
        }
        let model = FakeModelServer::start(options.scripts, options.sleeper).await?;
        let listener = TcpListener::bind((address, 0)).await?;
        let origin = format!("http://{}", listener.local_addr()?);
        let shared = Arc::new(Shared {
            data: Mutex::new(Data {
                bound: false,
                link_available: true,
                frame_limit: MAX_FRAMES,
                session: options.session,
                history_head: None,
                stored: options.history,
                frames: vec![],
                requests: vec![],
                first: VecDeque::new(),
                registrations: 0,
                closes: 0,
                actions: None,
                connection: None,
                quiet: CancellationToken::new(),
                deaf: CancellationToken::new(),
                pings: 0,
                bytes,
                persist: true,
                channels: None,
                team_role: RoleRoute::Absent,
                team_answers: None,
                tasks: None,
                task_sends: Vec::new(),
                task_messages_limit: None,
                decisions: VecDeque::new(),
                stalled: None,
            }),
            history_away: std::sync::atomic::AtomicBool::new(false),
            choice_late: std::sync::atomic::AtomicUsize::new(0),
            history_held: tokio::sync::watch::Sender::new(false),
            hold_close: std::sync::atomic::AtomicBool::new(false),
            bearer: format!("Bearer {}", options.token),
            model_origin: model.base_url().into(),
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(deadline())
                .build()
                .map_err(|_| io::Error::other("fake relay client"))?,
            cancel: CancellationToken::new(),
            changed: Notify::new(),
            connections: TaskTracker::new(),
            path: Mutex::new(CancellationToken::new()),
        });
        let app = routes(&shared);
        let cancel = shared.cancel.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(cancel.cancelled_owned())
                .await
        });
        Ok(Self {
            origin,
            shared,
            model: Some(model),
            task: Some(task),
        })
    }
    /// Returns the HTTP origin used by runtime configuration.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }
    /// Returns the WebSocket endpoint for testing the fake's own contract.
    #[must_use]
    pub fn link_url(&self) -> String {
        format!("ws{}/runtime/link", &self.origin[4..])
    }
    /// The conversation's channel memberships that `GET /runtime/channels` lists (ADR-0014); `None` answers 404, as a
    /// gateway without the channel routes does.
    pub fn set_channels(&self, channels: Option<Vec<serde_json::Value>>) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .channels = channels;
    }
    /// The person's tasks `GET /runtime/tasks` lists (ADR-0042), each a `TaskSummary` object; `None` answers 404, as
    /// a gateway without the task routes does. A message goes only to a listed task's id; any other is 404.
    pub fn set_tasks(&self, tasks: Option<Vec<serde_json::Value>>) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tasks = tasks;
    }
    /// While `Some(seconds)`, a task message is refused as the gateway refuses one past the task's hourly number:
    /// `429 task_messages_limit` with `Retry-After: seconds` (ADR-0042).
    pub fn set_task_messages_limit(&self, retry_after: Option<u64>) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .task_messages_limit = retry_after;
    }
    /// The task messages the fake took, in order.
    #[must_use]
    pub fn task_sends(&self) -> Vec<TaskSend> {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .task_sends
            .clone()
    }
    /// The agent-team role `GET /runtime/teams/role` answers (ADR-0034 slice 3); `None` answers 404, as a gateway
    /// without the team routes does.
    pub fn set_team_role(&self, role: Option<&str>) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .team_role = role.map_or(RoleRoute::Absent, |role| {
            RoleRoute::Role(role.to_owned(), None)
        });
    }
    /// What `POST /runtime/teams/members` and `GET /runtime/teams/messages` answer, each always the same.
    pub fn set_team_answers(&self, start: serde_json::Value, read: serde_json::Value) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .team_answers = Some((start, read));
    }
    /// The role and the reason `GET /runtime/teams/role` answers (ADR-0034's rounds amendment, A2).
    pub fn set_team_role_with(&self, role: &str, reason: &str) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .team_role = RoleRoute::Role(role.to_owned(), Some(reason.to_owned()));
    }
    /// Makes `GET /runtime/teams/role` never answer, as a gateway that hangs.
    pub fn hang_team_role(&self) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .team_role = RoleRoute::Hangs;
    }
    /// The decisions the engine relay answers with, in order (ADR-0013); once they run out it answers 503.
    pub fn set_decisions(&self, decisions: Vec<tqa_types::decision_v1::Response>) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .decisions = decisions.into();
    }
    /// Cuts or restores the runtime's network path, the way a link outage does. While it is down: a model
    /// or engine response already streaming is cut mid-body; every new request fails before response headers; the
    /// registered link goes silent (no pongs and no close frame), so only the runtime's own probe can notice; and its
    /// redials are refused. Restoring it lets the link register again. Actions `send` queues while it is down go to the
    /// silent connection and are dropped with it (and `send` blocks after 64); a test sends nothing while down (TK-U-028).
    pub fn set_path_down(&self, down: bool) {
        {
            let mut path = self
                .shared
                .path
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if down {
                path.cancel();
            } else if path.is_cancelled() {
                *path = CancellationToken::new();
            }
        }
        self.shared.changed.notify_waiters();
    }
    /// The current registered socket goes silent for good, the way a connection does whose other end went without a word:
    /// it is neither read nor written nor closed until the gateway stops, and nothing tells the runtime. The path stays
    /// up, so requests work and a redial registers (TK-U-060).
    pub fn go_silent(&self) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .quiet
            .cancel();
    }
    /// The current registered socket is read no more: the runtime's pings get no pong, while frames still go to it
    /// (TK-U-063).
    pub fn go_deaf(&self) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .deaf
            .cancel();
    }
    /// Returns the count of the runtime's own pings read, on all its sockets; a silent socket's aren't read.
    #[must_use]
    pub fn pings(&self) -> usize {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pings
    }
    /// Holds or releases the gateway's store, the way a slow journal does on the real gateway (RT-I-033, GW-I-127):
    /// while it is held the link still reads the socket and answers pings, but the runtime's frames wait unrecorded,
    /// in order (neither `frames` nor `stored` shows them); releasing it records them in the order they came.
    pub fn set_store_stalled(&self, stalled: bool) {
        socket::set_stalled(&self.shared, stalled);
    }
    /// What the gateway says stands before the task's last summary, for a runtime that asks from there on (revision 19): the
    /// head's form, where the history then begins, and the head; right or wrong.
    pub fn set_history_head(&self, head: Option<(u32, Seq, serde_json::Value)>) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .history_head = head;
    }
    /// While `away`, the stored history isn't answered (503), as by a gateway whose database is gone; the link goes on.
    pub fn set_history_away(&self, away: bool) {
        self.shared
            .history_away
            .store(away, std::sync::atomic::Ordering::SeqCst);
    }
    /// The next `answers` that name the choices of what is left out don't have the newest one, as of a gateway that hasn't
    /// stored it yet.
    pub fn set_choice_late(&self, answers: usize) {
        self.shared
            .choice_late
            .store(answers, std::sync::atomic::Ordering::SeqCst);
    }
    /// How many of those answers are still to come.
    #[must_use]
    pub fn choice_late(&self) -> usize {
        self.shared
            .choice_late
            .load(std::sync::atomic::Ordering::SeqCst)
    }
    /// While `held`, a question for the stored history waits for its answer, as with a slow database.
    pub fn hold_history(&self, held: bool) {
        self.shared.history_held.send_replace(held);
    }
    /// Forgets the stored events after `last`, as a database restored from a backup does.
    pub fn restore_through(&self, last: Seq) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stored
            .retain(|frame| seq(frame).is_some_and(|number| number <= last));
    }
    /// Enables or disables token authentication without changing the credential.
    pub fn set_bound(&self, bound: bool) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bound = bound;
    }
    /// Revokes authentication and drops the current connection.
    pub fn revoke(&self) {
        self.set_bound(false);
        self.disconnect();
    }
    /// Drops only the current socket; later registrations still work.
    pub fn disconnect(&self) {
        if let Some(cancel) = &self
            .shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .connection
        {
            cancel.cancel();
        }
    }
    /// Enables link registration, or drops the current link and returns 503 on subsequent redials.
    /// Relay streams stay alive so link availability is independent of model execution.
    pub fn set_link_available(&self, available: bool) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .link_available = available;
        if !available {
            self.disconnect();
        }
    }
    /// Selects an explicit observation bound for large replay tests, up to 131,072 frames.
    ///
    /// # Errors
    /// Rejects zero, oversized limits and limits smaller than the already recorded frame count.
    pub fn set_frame_limit(&self, limit: usize) -> io::Result<()> {
        let mut data = self
            .shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !(1..=MAX_REPLAY_FRAMES).contains(&limit)
            || data.frames.len().max(data.stored.len()) > limit
        {
            return Err(io::Error::other("fake frame limit"));
        }
        data.frame_limit = limit;
        Ok(())
    }
    /// Counts received socket frames without cloning a large replay history.
    #[must_use]
    pub fn frame_count(&self) -> usize {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .frames
            .len()
    }
    /// Changes whether observed sequenced frames are committed, to model a lost gateway acknowledgement.
    pub fn set_persist(&self, persist: bool) {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .persist = persist;
    }
    /// Replaces the next registration's snapshot for changed-contract tests.
    ///
    /// # Errors
    /// Rejects anything other than a valid session.config.
    pub fn set_session(&self, session: ClientFrame) -> io::Result<()> {
        if !matches!(&session, ClientFrame::SessionConfig { .. }) {
            return Err(io::Error::other("session required"));
        }
        ClientFrame::parse(&serde_json::to_vec(&session)?).map_err(io::Error::other)?;
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .session = session;
        Ok(())
    }
    /// Injects a first-frame protocol fault for one registration.
    ///
    /// # Errors
    /// Rejects oversized frames or more than 64 queued faults.
    pub fn first_frame(&self, text: String) -> io::Result<()> {
        let mut data = self
            .shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if text.len() > tqa_types::MAX_FRAME_BYTES || data.first.len() >= 64 {
            return Err(io::Error::other("fake fault limit"));
        }
        data.first.push_back(text);
        Ok(())
    }
    /// Sends one typed action to the current registered socket.
    ///
    /// # Errors
    /// Fails when disconnected, stopped or backpressured beyond the control deadline.
    pub async fn send(&self, frame: ClientFrame) -> io::Result<()> {
        self.send_text(serde_json::to_string(&frame).map_err(io::Error::other)?)
            .await
    }
    /// Sends one frame's text verbatim, for frames a newer gateway could send that do not parse
    /// here, such as a route with an unknown protocol.
    ///
    /// # Errors
    /// Fails when disconnected, stopped or backpressured beyond the control deadline.
    pub async fn send_text(&self, text: String) -> io::Result<()> {
        if text.len() > tqa_types::MAX_FRAME_BYTES {
            return Err(io::Error::other("fake frame limit"));
        }
        self.pass(Message::Text(text.into())).await
    }
    /// Pings the runtime over the current registered socket, as the real gateway does every 30 s; the fake sends none by
    /// itself (TK-U-060).
    ///
    /// # Errors
    /// Fails when disconnected, stopped or backpressured beyond the control deadline.
    pub async fn ping(&self) -> io::Result<()> {
        self.pass(Message::Ping(Vec::new().into())).await
    }
    async fn pass(&self, message: Message) -> io::Result<()> {
        let sender = self
            .shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clone()
            .ok_or_else(|| io::Error::other("no runtime link"))?;
        tokio::time::timeout(deadline(), sender.send(message))
            .await
            .map_err(io::Error::other)?
            .map_err(|_| io::Error::other("runtime link closed"))
    }
    /// Returns received frames in actual socket order, including controls and rejected sequences.
    #[must_use]
    pub fn frames(&self) -> Vec<ServerFrame> {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .frames
            .clone()
    }
    /// Returns only committed sequenced history.
    #[must_use]
    pub fn stored(&self) -> Vec<ServerFrame> {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stored
            .clone()
    }
    /// Returns credential-free link, history and relay request observations.
    #[must_use]
    pub fn requests(&self) -> Vec<GatewayRequest> {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .requests
            .clone()
    }
    /// Returns model request bodies captured by the reused fake model server.
    #[must_use]
    pub fn model_requests(&self) -> Vec<RecordedRequest> {
        self.model
            .as_ref()
            .map_or_else(Vec::new, FakeModelServer::requests)
    }
    /// Returns the count of authenticated WebSocket registrations.
    #[must_use]
    pub fn registrations(&self) -> usize {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .registrations
    }
    /// Returns the count of WebSocket close frames the runtime sent.
    #[must_use]
    pub fn closes(&self) -> usize {
        self.shared
            .data
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closes
    }
    /// Holds (or releases) the gateway's Close reply to a runtime that closes the link.
    pub fn hold_close_reply(&self, hold: bool) {
        self.shared
            .hold_close
            .store(hold, std::sync::atomic::Ordering::SeqCst);
        self.shared.changed.notify_waiters();
    }
    /// Waits for at least the given number of received frames.
    ///
    /// # Errors
    /// Fails after the bounded real control deadline; model time remains injected.
    pub async fn wait_for_frames(&self, count: usize) -> io::Result<()> {
        self.wait_for(|data| data.frames.len() >= count).await
    }
    /// Waits for at least the given number of authenticated registrations.
    ///
    /// # Errors
    /// Fails after the bounded real control deadline.
    pub async fn wait_for_registrations(&self, count: usize) -> io::Result<()> {
        self.wait_for(|data| data.registrations >= count).await
    }
    async fn wait_for(&self, ready: impl Fn(&Data) -> bool) -> io::Result<()> {
        tokio::time::timeout(deadline(), self.wait_ready(ready))
            .await
            .map_err(io::Error::other)
    }
    async fn wait_ready(&self, ready: impl Fn(&Data) -> bool) {
        loop {
            let notified = self.shared.changed.notified();
            if self.is_ready(&ready) {
                return;
            }
            notified.await;
        }
    }
    fn is_ready(&self, ready: &impl Fn(&Data) -> bool) -> bool {
        ready(
            &self
                .shared
                .data
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }
    /// Cancels and joins both servers and every upgraded connection.
    ///
    /// # Errors
    /// Reports a server failure or bounded cleanup timeout.
    pub async fn shutdown(mut self) -> io::Result<()> {
        self.shared.cancel.cancel();
        self.disconnect();
        if let Some(model) = self.model.take() {
            model.shutdown().await?;
        }
        self.shared.connections.close();
        tokio::time::timeout(deadline(), self.shared.connections.wait())
            .await
            .map_err(io::Error::other)?;
        if let Some(mut task) = self.task.take() {
            match tokio::time::timeout(deadline(), &mut task).await {
                Ok(result) => result.map_err(io::Error::other)??,
                Err(error) => {
                    task.abort();
                    let _ = task.await;
                    return Err(io::Error::other(error));
                }
            }
        }
        Ok(())
    }
}
impl Drop for FakeGateway {
    fn drop(&mut self) {
        self.shared.cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
fn seq(frame: &ServerFrame) -> Option<tqa_types::Seq> {
    match frame {
        ServerFrame::Event { seq, .. } | ServerFrame::PermissionRequest { seq, .. } => Some(*seq),
        ServerFrame::Error { seq, .. } => *seq,
        _ => None,
    }
}

/// The fake's routes, each answered from `shared`.
fn routes(shared: &Arc<Shared>) -> Router {
    Router::new()
        .route("/runtime/link", get(socket::upgrade))
        .route("/runtime/history", get(http::history))
        .route("/runtime/channels", get(http::channels))
        .route("/runtime/teams/role", get(http::team_role))
        .route("/runtime/teams/members", post(http::team_start))
        .route("/runtime/teams/messages", get(http::team_read))
        .route("/runtime/tasks", get(http::tasks))
        .route("/runtime/tasks/{id}/messages", post(http::task_send))
        .route("/relay/r/{route}/chat/completions", post(http::relay))
        .route("/relay/r/{route}/responses", post(http::relay))
        .route("/relay/r/{route}/messages", post(http::relay))
        .route("/relay/d/{engine}/v1/{point}", post(http::decision))
        .layer(from_fn_with_state(shared.clone(), path::guard))
        .with_state(shared.clone())
}
