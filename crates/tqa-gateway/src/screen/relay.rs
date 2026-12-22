//! The live Screen panel's socket (ADR-0039 sections 5 and 6): `GET /api/v1/conversations/{id}/screen`, the owner's
//! viewer, paired with a bridge of its own from the sandbox and relayed both ways. Without a session or with a wrong
//! `Origin` it's refused before the upgrade; every other refusal upgrades and closes at once with an application close
//! code, since a page can't read a refused upgrade. A viewer that loses its picture is told why: `sandbox_not_running`
//! when the task has no sandbox, `screen_unavailable` when a bridge dropped or never came (the panel retries). What
//! the viewer sends passes the client filter (view-only unless it holds Take over); the gateway's text frames say who
//! holds the screen. Take over cancels the active run as Stop does and holds every queued turn until the hand-back,
//! which wakes them. A held screen whose bridge drops while the sandbox still runs keeps its holder's socket and hold
//! for up to 60 s, until the runtime's next bridge resumes the picture (ADR-0039 section 6, amended 19 Dec 2026); the
//! hand-back's notice names what ended the Take over, from the side that ended it.
use super::{
    SCREENS, cause,
    record::{Notice, record},
    rfb::ClientFilter,
    viewers::{Full, Holder, ViewerId, next_viewer},
};
use crate::{GatewayError, app::State, auth::Authz, auth::User, auth::check_origin};
use axum::{
    extract::{
        Path,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::HeaderMap,
    response::Response,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tqa_types::{ClientFrame, ConversationId, ScreenEnded, ScreenEndedWhy};

/// How long a viewer waits for the runtime's bridge before it's told why none came.
const BRIDGE_WAIT: Duration = Duration::from_secs(35);

/// How long a held screen waits for a new bridge after one drops with the sandbox still running (GW-I-502): the
/// runtime's first five redials come within about 31 s and the desktop's VNC server may take 5 s more. The gateway's
/// own bound, not a setting; a test shortens it.
static BRIDGE_BACK_MS: AtomicU64 = AtomicU64::new(60_000);

fn bridge_back() -> Duration {
    Duration::from_millis(BRIDGE_BACK_MS.load(Ordering::Relaxed))
}

/// Shortens [`bridge_back`] for GW-I-502's tests.
#[cfg(feature = "testing")]
pub(super) fn bridge_back_for_test(wait: Duration) {
    BRIDGE_BACK_MS.store(
        u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
}

/// How often the bridge wait looks for a sandbox's end the manager noted, or a sandbox no longer running.
const WAIT_TICK: Duration = Duration::from_millis(250);

/// How long a new bridge's handshake may take before the wait goes on for another.
const HANDSHAKE_WAIT: Duration = Duration::from_secs(10);

/// What ended a Take over: how the notice says it, and why with a sandbox's end.
type Ended = (ScreenEnded, Option<ScreenEndedWhy>);

const PAGE_CLOSED: Ended = (ScreenEnded::PageClosed, None);

/// `GET /api/v1/conversations/{id}/screen` (WebSocket).
///
/// # Errors
/// `401` without a session and `403` with a wrong `Origin`, before the upgrade; everything else is a close code.
pub(crate) async fn view(
    axum::extract::State(state): axum::extract::State<Arc<State>>,
    Authz(user): Authz,
    Path(id): Path<ConversationId>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, GatewayError> {
    check_origin(&headers, &state.config.public_origin, false)?;
    Ok(upgrade.on_upgrade(move |socket| serve(state, user, id, socket)))
}

/// Closes `socket` with an application code and the error code as its reason.
async fn close(mut socket: WebSocket, code: u16, reason: &'static str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })))
        .await;
}

/// The refusal a viewer gets after the upgrade, if any: `4403 forbidden`, `4404 not_found`, `4409 no_desktop` or
/// `4409 sandbox_not_running`.
async fn refusal(state: &State, user: &User, id: &ConversationId) -> Option<(u16, &'static str)> {
    match crate::conversations::authorize(state, user, id, false).await {
        Err(GatewayError::Forbidden(_)) => return Some((4403, "forbidden")),
        Err(GatewayError::NotFound) => return Some((4404, "not_found")),
        Err(_) => return Some((1011, "store_unavailable")),
        Ok(_) => {}
    }
    match super::declares_desktop(state, id).await {
        Ok(true) => {}
        Ok(false) => return Some((4409, "no_desktop")),
        Err(_) => return Some((1011, "store_unavailable")),
    }
    match running(state, id).await {
        Ok(true) => None,
        Ok(false) => Some((4409, "sandbox_not_running")),
        Err(_) => Some((1011, "store_unavailable")),
    }
}

/// Whether the task's desktop is running: its runtime's link is up, or its sandbox is starting or live. The link alone
/// can't say: it is down for a moment while the runtime redials (within seconds of a gateway restart), and a viewer that
/// came first was told the desktop wasn't running, which the page doesn't retry by itself (WEB-E2E-073, GW-I-274).
async fn running(state: &State, id: &ConversationId) -> Result<bool, GatewayError> {
    if state.links.connected(id) {
        return Ok(true);
    }
    let id = crate::conversations::uuid(id)?;
    crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query_scalar!(
            "SELECT EXISTS (SELECT 1 FROM sandbox_instances WHERE conversation_id=$1 AND phase IN ('starting','live')) AS \"live!\"",
            id
        )
        .fetch_one(&state.pool)
        .await?)
    })
    .await
}

async fn serve(state: Arc<State>, user: User, id: ConversationId, socket: WebSocket) {
    if let Some((code, reason)) = refusal(&state, &user, &id).await {
        return close(socket, code, reason).await;
    }
    let viewer = next_viewer();
    let opened = SCREENS.with(&id, |screen| {
        screen.open(viewer).map(|open| (open, screen.away()))
    });
    let Some(Ok(((paired, control), away))) = opened else {
        return close(socket, 4409, "screen_viewers").await;
    };
    let mut socket = socket;
    // The holder's screen is reconnecting: this tab is told at once who holds it, not after the wait (GW-I-502).
    if away {
        // Copied out first: the watch's read guard must not live across an await.
        let holder = *control.borrow();
        if socket.send(control_away(holder, viewer)).await.is_err() {
            return leave(&state, &user, &id, viewer, PAGE_CLOSED).await;
        }
    }
    let bridge = tokio::time::timeout(BRIDGE_WAIT, paired).await;
    let Ok(Ok(bridge)) = bridge else {
        leave(&state, &user, &id, viewer, PAGE_CLOSED).await;
        return close(socket, 4409, unavailable(&state, &id).await).await;
    };
    let mut control = control;
    let mut filter = ClientFilter::new();
    // The holder is copied out first: the watch's read guard must not live across an await.
    let now = *control.borrow_and_update();
    // The last control frame this viewer was sent: a change that says nothing new to it (another viewer's late grant
    // settled) isn't sent again.
    let mut sent = self::control(now, viewer);
    if socket.send(sent.clone()).await.is_err() {
        SCREENS.with(&id, super::viewers::Screen::bridge_closed);
        return leave(&state, &user, &id, viewer, PAGE_CLOSED).await;
    }
    let mut bridge = bridge;
    let link = (&state, &user, &id);
    loop {
        let ended = relay(
            link,
            (socket, bridge),
            (viewer, &mut control),
            (&mut filter, &mut sent),
        )
        .await;
        SCREENS.with(&id, super::viewers::Screen::bridge_closed);
        match ended {
            Relayed::PageGone => return leave(&state, &user, &id, viewer, PAGE_CLOSED).await,
            Relayed::Close(socket, code, reason) => {
                leave(&state, &user, &id, viewer, PAGE_CLOSED).await;
                return close(socket, code, reason).await;
            }
            Relayed::BridgeGone(page) => {
                let Some((page, again, now)) =
                    bridge_gone(link, page, viewer, (&mut filter, &mut control)).await
                else {
                    return;
                };
                socket = page;
                bridge = again;
                sent = now;
            }
        }
    }
}

/// The viewer's bridge dropped: a held screen waits for the runtime's next one (GW-I-502), anything else is closed at
/// once and retries (as before 18.6.0). The page, the new bridge and the control frame sent to the page when it
/// resumes; `None` once the viewer has left.
async fn bridge_gone(
    (state, user, id): (&Arc<State>, &User, &ConversationId),
    page: WebSocket,
    viewer: ViewerId,
    (filter, control): (&mut ClientFilter, &mut tokio::sync::watch::Receiver<Holder>),
) -> Option<(WebSocket, WebSocket, Message)> {
    let holds = SCREENS
        .with(id, |screen| screen.holds(viewer))
        .unwrap_or(false);
    if !holds {
        leave(state, user, id, viewer, PAGE_CLOSED).await;
        close(page, 4409, unavailable(state, id).await).await;
        return None;
    }
    SCREENS.with(id, |screen| screen.set_away(true));
    let waited = wait_for_bridge((state, user, id), page, viewer, (filter, control)).await;
    SCREENS.with(id, |screen| screen.set_away(false));
    match waited {
        Waited::Resumed(resumed) => {
            let (mut page, again) = *resumed;
            let sent = self::control(*control.borrow_and_update(), viewer);
            if page.send(sent.clone()).await.is_err() {
                SCREENS.with(id, super::viewers::Screen::bridge_closed);
                leave(state, user, id, viewer, PAGE_CLOSED).await;
                return None;
            }
            Some((page, again, sent))
        }
        Waited::Ended(page, ended) => {
            leave(state, user, id, viewer, ended).await;
            if let Some(page) = page {
                close(*page, 4409, unavailable(state, id).await).await;
            }
            None
        }
    }
}

/// The viewer is gone: when it held the screen, Take over ends with `ended` and the held turns may start.
async fn leave(
    state: &Arc<State>,
    user: &User,
    id: &ConversationId,
    viewer: ViewerId,
    ended: Ended,
) {
    let held = SCREENS
        .with(id, |screen| {
            let noticed = screen.take_notice(viewer);
            screen
                .close(viewer, Instant::now())
                .map(|held| (held, noticed))
        })
        .flatten();
    if let Some((held, noticed)) = held {
        handed_back(state, user, id, (held, noticed), ended).await;
    }
}

/// Records the end of a Take over, after its Take over's notice (`noticed`): a hand-back before control came, or a page
/// closed right after the press, was recorded first while that notice still waited behind the run's cancel, so the page
/// showed them the wrong way round and the next start took the Desktop for one still held (GW-I-544). The wait is
/// bounded by the reset's; the screen is free meanwhile.
async fn handed_back(
    state: &Arc<State>,
    user: &User,
    id: &ConversationId,
    (held, noticed): (Duration, Option<tokio::sync::oneshot::Receiver<()>>),
    (ended, why): Ended,
) {
    // The gateway is stopping: its sockets close with it, and its next start records the hand-back as `restart`.
    if state.cancel.is_cancelled() {
        return;
    }
    cause::forget(id);
    if let Some(noticed) = noticed
        && tokio::time::timeout(RESET_WAIT, noticed).await.is_err()
    {
        tracing::info!("a hand-back recorded before its Take over's notice was stored");
    }
    let notice = Notice::HandedBack {
        seconds: held.as_secs(),
        ended,
        why,
    };
    if let Err(error) = record(state, id, user, notice).await {
        tracing::warn!(code = error.code(), "a hand-back's notice wasn't recorded");
    }
    if let Err(error) = state.manager.schedule(id) {
        tracing::warn!(
            code = error.code(),
            "the held turns weren't woken after a hand-back"
        );
    }
}

/// How long after a Take over's press control is granted at the latest: marked late when the cancelled run's end reset
/// isn't confirmed by then. Counted from the press, so a slow database or cancel can't push `you` past it.
pub(super) const RESET_WAIT: Duration = Duration::from_secs(10);

/// Takes over for `viewer`: the active run is cancelled as Stop does, and the notice recorded. Control is granted once
/// the runtime's run-end reset is over (`screen.reset`), so it can't clear a sign-in made under control: the cancelled
/// run's, or that of a run that had just ended. At once when there is none to wait for (GW-U-155, GW-I-230). All of
/// it runs off the relay, so the picture keeps coming meanwhile.
fn taken_over(state: &Arc<State>, user: &User, id: &ConversationId, viewer: ViewerId) {
    let deadline = tokio::time::Instant::now() + RESET_WAIT;
    // The resets so far, noted before the run is read: one that comes meanwhile still counts as the cancelled run's.
    let resets = SCREENS.with(id, |screen| {
        let resets = screen.resets();
        let before = resets.borrow().done;
        (resets, before)
    });
    let (sent, cancelled) = tokio::sync::oneshot::channel();
    let (stored, noticed) = tokio::sync::oneshot::channel();
    SCREENS.with(id, |screen| screen.notice_coming(viewer, noticed));
    let (state, user, id) = (state.clone(), user.clone(), id.clone());
    let conversation = id.clone();
    // The cancel and the notice always finish, even past the deadline. Control waits for both: given before the notice
    // was stored, a stop in between left no notice, and the next start didn't know the screen was held (GW-I-542). The
    // cancel comes first, so the notice still follows it in the transcript; one that can't be stored refuses nothing.
    // A hand-back waits for the notice too (`stored`), so it is never recorded before it (GW-I-544).
    tokio::spawn(async move {
        let cancelled = cancel_run(&state, &id).await;
        if let Err(error) = record(&state, &id, &user, Notice::TakenOver).await {
            tracing::warn!(code = error.code(), "a Take over's notice wasn't recorded");
        }
        let _ = stored.send(());
        let _ = sent.send(cancelled);
    });
    tokio::spawn(async move {
        let over = async {
            let cancelled = cancelled.await.unwrap_or(false);
            let Some((resets, before)) = resets else {
                return true;
            };
            super::viewers::reset_over(resets, before, cancelled).await
        };
        let ready = matches!(tokio::time::timeout_at(deadline, over).await, Ok(true));
        if !ready {
            tracing::info!("Take over granted before the run's end reset was confirmed");
        }
        SCREENS.grant(&conversation, viewer, ready);
    });
}

/// Cancels the task's active run, as Stop does: whether a cancel reached the runtime.
async fn cancel_run(state: &State, id: &ConversationId) -> bool {
    let run = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        let mut connection = state.pool.acquire().await?;
        crate::teams::store::current_run(&mut connection, crate::conversations::uuid(id)?).await
    })
    .await;
    let Ok(Some(run)) = run else {
        return false;
    };
    let Ok(run_id) = run.parse::<tqa_types::RunId>() else {
        return false;
    };
    match state
        .links
        .deliver(id, ClientFrame::RunCancel { run_id })
        .await
    {
        Ok(()) => true,
        Err(error) => {
            tracing::debug!(code = error.code(), "Take over's cancel was not delivered");
            false
        }
    }
}

/// Why a viewer lost its picture: the sandbox isn't running (the task has none; the panel waits for the next run), or
/// the screen isn't available just now (a bridge dropped or never came while the sandbox lives, its link up or
/// redialling; the panel retries). A store that can't say gets the retried one.
async fn unavailable(state: &State, id: &ConversationId) -> &'static str {
    if matches!(running(state, id).await, Ok(false)) {
        "sandbox_not_running"
    } else {
        "screen_unavailable"
    }
}

/// The gateway's text frame telling this viewer who holds the screen.
/// With `you` only, and never both: `ready` false when control was granted before the run's end reset was confirmed (a
/// sign-in made now may not last, GW-U-155); `reset_ok` false when the reset couldn't empty the browser's profile
/// (earlier sign-ins may still be there, GW-U-156). Live only, never stored.
fn control(holder: Holder, viewer: ViewerId) -> Message {
    let (holder, extra) = match holder {
        Holder::Nobody => ("none", ""),
        Holder::Viewer(holding) if holding == viewer => ("you", ""),
        Holder::Late(holding) if holding == viewer => ("you", r#","ready":false"#),
        Holder::Unclean(holding) if holding == viewer => ("you", r#","reset_ok":false"#),
        Holder::Viewer(_) | Holder::Late(_) | Holder::Unclean(_) => ("other", ""),
    };
    Message::Text(format!(r#"{{"type":"control","holder":"{holder}"{extra}}}"#).into())
}

/// What came of a viewer's text frame.
enum Command {
    Done,
    /// Neither Take over nor a hand-back: the viewer is refused.
    Invalid,
    /// A Take over of a Desktop that is being closed: the viewer is refused (GW-I-503).
    Stopping,
    /// The viewer's socket is gone.
    Gone,
}

/// A viewer's text frame: Take over, or a hand-back.
async fn command(
    state: &Arc<State>,
    user: &User,
    id: &ConversationId,
    viewer: ViewerId,
    (socket, text): (&mut WebSocket, &str),
) -> Command {
    match text {
        r#"{"type":"take_over"}"# => {
            match SCREENS.take_over(id, viewer, Instant::now()) {
                Some(Ok(true)) => {
                    // A new Take over, on a sandbox that runs: nothing noted before it is its own.
                    cause::forget(id);
                    taken_over(state, user, id, viewer);
                }
                Some(Err(Full::Stopping)) => return Command::Stopping,
                // Another tab holds it (granted, or still waiting for the reset): this one keeps its picture and is told.
                Some(Err(_)) => {
                    let other = Message::Text(r#"{"type":"control","holder":"other"}"#.into());
                    if socket.send(other).await.is_err() {
                        return Command::Gone;
                    }
                }
                Some(Ok(false)) | None => {}
            }
            Command::Done
        }
        r#"{"type":"hand_back"}"# => {
            let held = SCREENS
                .with(id, |screen| {
                    let noticed = screen.take_notice(viewer);
                    screen
                        .hand_back(viewer, Instant::now())
                        .map(|held| (held, noticed))
                })
                .flatten();
            if let Some(held) = held {
                handed_back(state, user, id, held, (ScreenEnded::HandBack, None)).await;
            }
            Command::Done
        }
        _ => Command::Invalid,
    }
}

/// How one bridge's relay ended.
enum Relayed {
    /// The page's socket is gone: closed, an error, or a send that failed.
    PageGone,
    /// The viewer is refused: closed with this code.
    Close(WebSocket, u16, &'static str),
    /// The bridge closed or failed under the viewer, whose socket is still open.
    BridgeGone(WebSocket),
}

/// Relays until either side ends. The filter and the last control frame sent outlive one bridge.
async fn relay(
    (state, user, id): (&Arc<State>, &User, &ConversationId),
    (mut socket, mut bridge): (WebSocket, WebSocket),
    (viewer, holder): (ViewerId, &mut tokio::sync::watch::Receiver<Holder>),
    (filter, sent): (&mut ClientFilter, &mut Message),
) -> Relayed {
    let ended = loop {
        let due = filter.next_due();
        tokio::select! {
            from_page = socket.recv() => match from_page {
                Some(Ok(Message::Binary(bytes))) => {
                    let holds = SCREENS.with(id, |screen| screen.holds(viewer)).unwrap_or(false);
                    let Ok(forward) = filter.feed(&bytes, holds, Instant::now()) else {
                        break Relayed::Close(socket, 1008, "invalid_frame");
                    };
                    if !forward.is_empty() && bridge.send(Message::Binary(forward.into())).await.is_err() {
                        break Relayed::BridgeGone(socket);
                    }
                }
                Some(Ok(Message::Text(text))) => match command(state, user, id, viewer, (&mut socket, &text)).await {
                    Command::Done => {}
                    Command::Invalid => break Relayed::Close(socket, 1008, "invalid_frame"),
                    Command::Stopping => break Relayed::Close(socket, 4409, "sandbox_stopping"),
                    Command::Gone => break Relayed::PageGone,
                },
                Some(Ok(Message::Close(_)) | Err(_)) | None => break Relayed::PageGone,
                Some(Ok(_)) => {}
            },
            from = bridge.recv() => match from {
                Some(Ok(Message::Binary(bytes))) => {
                    if socket.send(Message::Binary(bytes)).await.is_err() {
                        break Relayed::PageGone;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break Relayed::BridgeGone(socket),
                Some(Ok(_)) => {}
            },
            changed = holder.changed() => {
                if changed.is_err() {
                    break Relayed::PageGone;
                }
                let now = *holder.borrow_and_update();
                // The screen left this viewer: whatever it still had pressed is let go first.
                if !matches!(now, Holder::Viewer(holding) | Holder::Late(holding) | Holder::Unclean(holding) if holding == viewer)
                    && let Some(release) = filter.release()
                    && bridge.send(Message::Binary(release.into())).await.is_err()
                {
                    break Relayed::BridgeGone(socket);
                }
                let next = control(now, viewer);
                if next != *sent {
                    if socket.send(next.clone()).await.is_err() {
                        break Relayed::PageGone;
                    }
                    *sent = next;
                }
            }
            () = sleep_until(due), if due.is_some() => {
                if let Some(request) = filter.due(Instant::now())
                    && bridge.send(Message::Binary(request.into())).await.is_err()
                {
                    break Relayed::BridgeGone(socket);
                }
            }
        }
    };
    // However the relay ended, nothing this viewer pressed stays down on the desktop.
    if let Some(release) = filter.release() {
        let _ = bridge.send(Message::Binary(release.into())).await;
    }
    ended
}

/// How a held screen's wait for a new bridge ended.
enum Waited {
    /// The runtime's next bridge came and took the viewer's set-up: the relay goes on with it.
    Resumed(Box<(WebSocket, WebSocket)>),
    /// The Take over ended, so: the viewer's socket, if still open, to close.
    Ended(Option<Box<WebSocket>>, Ended),
}

/// The holder's bridge dropped (ADR-0039 section 6, amended 19 Dec 2026; GW-I-502). A sandbox's end the manager noted,
/// or a sandbox no longer running, ends the Take over at once with that cause. Otherwise the holder keeps its socket
/// and hold, is told the screen is reconnecting, and what it sends is dropped (it can't see what it would type into),
/// until the runtime's next bridge, at most [`bridge_back`]. The other ends win as they would have meanwhile: the page
/// closing, Hand back, the sandbox's end or the person's access, a restart.
async fn wait_for_bridge(
    (state, user, id): (&Arc<State>, &User, &ConversationId),
    mut page: WebSocket,
    viewer: ViewerId,
    (filter, holder): (&mut ClientFilter, &mut tokio::sync::watch::Receiver<Holder>),
) -> Waited {
    if let Some(noted) = cause::take(id) {
        return Waited::Ended(Some(Box::new(page)), noted.ended());
    }
    if matches!(running(state, id).await, Ok(false)) {
        return Waited::Ended(Some(Box::new(page)), gone(id));
    }
    let away = control_away(*holder.borrow_and_update(), viewer);
    if page.send(away).await.is_err() {
        return Waited::Ended(None, PAGE_CLOSED);
    }
    let Some(mut paired) = SCREENS.with(id, |screen| screen.ask(viewer)) else {
        return Waited::Ended(Some(Box::new(page)), (ScreenEnded::BridgeLost, None));
    };
    let deadline = tokio::time::Instant::now() + bridge_back();
    let mut tick = tokio::time::interval(WAIT_TICK);
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => {
                return Waited::Ended(Some(Box::new(page)), (ScreenEnded::BridgeLost, None));
            }
            () = state.cancel.cancelled() => return Waited::Ended(None, PAGE_CLOSED),
            from_page = page.recv() => match from_page {
                // Framed and judged as ever, then dropped: nothing typed during the wait is ever sent.
                Some(Ok(Message::Binary(bytes))) => {
                    if filter.feed(&bytes, false, Instant::now()).is_err() {
                        let _ = page
                            .send(Message::Close(Some(CloseFrame { code: 1008, reason: "invalid_frame".into() })))
                            .await;
                        return Waited::Ended(None, PAGE_CLOSED);
                    }
                }
                Some(Ok(Message::Text(text))) => match command(state, user, id, viewer, (&mut page, &text)).await {
                    Command::Done => {
                        // Handed back: the Take over is over, recorded as such; the page retries as a viewer.
                        if !SCREENS.with(id, |screen| screen.holds(viewer)).unwrap_or(false) {
                            return Waited::Ended(Some(Box::new(page)), PAGE_CLOSED);
                        }
                    }
                    Command::Invalid => {
                        let _ = page
                            .send(Message::Close(Some(CloseFrame { code: 1008, reason: "invalid_frame".into() })))
                            .await;
                        return Waited::Ended(None, PAGE_CLOSED);
                    }
                    // Its own hold has begun already, so it asks for none that a closing could refuse.
                    Command::Stopping | Command::Gone => return Waited::Ended(None, PAGE_CLOSED),
                },
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Waited::Ended(None, PAGE_CLOSED),
                Some(Ok(_)) => {}
            },
            came = &mut paired => {
                let Ok(mut bridge) = came else {
                    return Waited::Ended(Some(Box::new(page)), (ScreenEnded::BridgeLost, None));
                };
                if handshake_again(&mut bridge, filter.set_up()).await.is_some() {
                    return Waited::Resumed(Box::new((page, bridge)));
                }
                // That one failed: it is let go, and the wait goes on for the next.
                SCREENS.with(id, super::viewers::Screen::bridge_closed);
                let _ = bridge.send(Message::Close(None)).await;
                match SCREENS.with(id, |screen| screen.ask(viewer)) {
                    Some(next) => paired = next,
                    None => return Waited::Ended(Some(Box::new(page)), (ScreenEnded::BridgeLost, None)),
                }
            }
            _ = tick.tick() => {
                if let Some(noted) = cause::take(id) {
                    return Waited::Ended(Some(Box::new(page)), noted.ended());
                }
                if matches!(running(state, id).await, Ok(false)) {
                    return Waited::Ended(Some(Box::new(page)), gone(id));
                }
            }
        }
    }
}

/// What ended a Take over whose sandbox is no longer running: the cause the manager noted, looked for again, since it
/// may have been noted while the read of the sandbox was under way (a teardown notes it before it stops anything);
/// otherwise the sandbox was lost.
fn gone(id: &ConversationId) -> Ended {
    cause::take(id).map_or(
        (ScreenEnded::SandboxEnded, Some(ScreenEndedWhy::Lost)),
        cause::Cause::ended,
    )
}

/// The control frame that tells the holder its screen is reconnecting, control kept.
fn control_away(holder: Holder, viewer: ViewerId) -> Message {
    let Message::Text(text) = control(holder, viewer) else {
        return control(holder, viewer);
    };
    let away = text.as_str().strip_suffix('}').map_or_else(
        || text.to_string(),
        |open| format!(r#"{open},"reconnecting":true}}"#),
    );
    Message::Text(away.into())
}

/// The next `need` bytes the new bridge's server sends, past any split; `None` once it closes.
async fn server_bytes(
    bridge: &mut WebSocket,
    buffer: &mut Vec<u8>,
    need: usize,
) -> Option<Vec<u8>> {
    while buffer.len() < need {
        match bridge.recv().await? {
            Ok(Message::Binary(bytes)) => buffer.extend_from_slice(&bytes),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
    Some(buffer.drain(..need).collect())
}

/// The longest desktop name a `ServerInit` may carry for the gateway to read past it.
const MAX_SERVER_NAME: usize = 4096;

/// A new bridge's RFB handshake, made by the gateway for the page, whose own was made on the bridge before (RFB 3.7 or
/// 3.8 with no security, shared, as the filter allows the page). Then the page's own pixel format and encodings, and a
/// request for the whole picture, so the page's picture resumes as it reads it. `None` when the server answers
/// otherwise or not within [`HANDSHAKE_WAIT`].
async fn handshake_again(bridge: &mut WebSocket, set_up: Vec<u8>) -> Option<()> {
    let made = async {
        let mut buffer = Vec::new();
        let version = server_bytes(bridge, &mut buffer, 12).await?;
        let eight = match version.as_slice() {
            b"RFB 003.008\n" => true,
            b"RFB 003.007\n" => false,
            _ => return None,
        };
        bridge.send(Message::Binary(version.into())).await.ok()?;
        let count = usize::from(*server_bytes(bridge, &mut buffer, 1).await?.first()?);
        let types = server_bytes(bridge, &mut buffer, count).await?;
        if !types.contains(&1) {
            return None;
        }
        bridge.send(Message::Binary(vec![1].into())).await.ok()?;
        if eight && server_bytes(bridge, &mut buffer, 4).await? != [0, 0, 0, 0] {
            return None;
        }
        bridge.send(Message::Binary(vec![1].into())).await.ok()?;
        let init = server_bytes(bridge, &mut buffer, 24).await?;
        let name =
            usize::try_from(u32::from_be_bytes([init[20], init[21], init[22], init[23]])).ok()?;
        if name > MAX_SERVER_NAME {
            return None;
        }
        server_bytes(bridge, &mut buffer, name).await?;
        if !set_up.is_empty() {
            bridge.send(Message::Binary(set_up.into())).await.ok()?;
        }
        let mut whole = vec![3, 0, 0, 0, 0, 0];
        whole.extend_from_slice(&init[0..4]);
        bridge.send(Message::Binary(whole.into())).await.ok()?;
        Some(())
    };
    tokio::time::timeout(HANDSHAKE_WAIT, made)
        .await
        .ok()
        .flatten()
}

async fn sleep_until(due: Option<Instant>) {
    if let Some(due) = due {
        tokio::time::sleep_until(due.into()).await;
    }
}
