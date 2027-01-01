//! The live Screen panel's socket (ADR-0039 sections 5 and 6): `GET /api/v1/conversations/{id}/screen`, the owner's
//! viewer, paired with a bridge of its own from the sandbox and relayed both ways. Without a session or with a wrong
//! `Origin` it's refused before the upgrade; every other refusal upgrades and closes at once with an application close
//! code, since a page can't read a refused upgrade. A viewer that loses its picture is told why: `sandbox_not_running`
//! when the task has no sandbox, `screen_unavailable` when a bridge dropped or never came (the panel retries). What
//! the viewer sends passes the client filter (view-only unless it holds Take over); the gateway's text frames say who
//! holds the screen. Take over cancels the active run as Stop does and holds every queued turn until the hand-back,
//! which wakes them. A held screen whose bridge drops while the sandbox still runs keeps its holder's socket and hold
//! for up to 60 s, until the runtime's next bridge resumes the picture (ADR-0039 section 6, amended 19 Dec 2026); the
//! hand-back's notice names what ended the Take over, from the side that ended it. A screen
//! closes with `4401 unauthorized` once its person may look no more (`auth::looking`, GW-I-460): their sign-in was taken
//! away, or its time ran out, which never ends a held one (GW-I-607).
use super::{
    SCREENS, cause,
    record::{Notice, record},
    rfb::ClientFilter,
    viewers::{Full, Holder, ViewerId, next_viewer},
};
use crate::{GatewayError, app::State, auth::Line, auth::User, auth::Viewing, auth::check_origin};
use axum::{
    body::Bytes,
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

/// A sixth of [`bridge_back`], 10 s: how long the server behind a new bridge has for its first words before the next one is
/// asked for, how long the holder's page has at least to begin anew on it, and how long a screen must have been back for
/// its next drop to be a wait of its own.
fn settling() -> Duration {
    bridge_back() / 6
}

/// Tells the holder's page that the desktop's screen is back, on a connection of its own.
const SCREEN_BACK: &str = r#"{"type":"screen_back"}"#;
/// The page's answer: its reader of the screen begins anew, and nothing of the old one comes after this.
const SCREEN_READY: &str = r#"{"type":"screen_ready"}"#;

/// What ended a Take over: how the notice says it, and why with a sandbox's end.
type Ended = (ScreenEnded, Option<ScreenEndedWhy>);

const PAGE_CLOSED: Ended = (ScreenEnded::PageClosed, None);

/// The close of a screen whose person may look no more.
const SIGNED_OUT: (u16, &str) = (4401, "unauthorized");

/// `GET /api/v1/conversations/{id}/screen` (WebSocket).
///
/// # Errors
/// `401` without a session and `403` with a wrong `Origin`, before the upgrade; everything else is a close code.
pub(crate) async fn view(
    axum::extract::State(state): axum::extract::State<Arc<State>>,
    viewing: Viewing,
    Path(id): Path<ConversationId>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, GatewayError> {
    check_origin(&headers, &state.config.public_origin, false)?;
    Ok(upgrade.on_upgrade(move |socket| serve(state, viewing, id, socket)))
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
pub(crate) async fn running(state: &State, id: &ConversationId) -> Result<bool, GatewayError> {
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

/// What a viewer's relay is about: the gateway, the person, their task, and their place among the open lines.
type Link<'a> = (&'a Arc<State>, &'a User, &'a ConversationId, &'a Line);

/// The viewer's first bridge, once its person has been asked about again: they may have signed out while the screen
/// waited, and a Desktop never opens after that, not for a moment. `None` when none came or the right to look has ended.
async fn first_bridge(
    place: &Line,
    paired: tokio::sync::oneshot::Receiver<super::bridge::Lent<WebSocket>>,
) -> Option<WebSocket> {
    let bridge = tokio::select! {
        biased;
        () = place.over() => return None,
        bridge = tokio::time::timeout(BRIDGE_WAIT, paired) => bridge.ok()?.ok()?,
    };
    // Not accepted before the answer: dropped, it frees its count.
    if place.ended_by_now().await {
        return None;
    }
    bridge.accept()
}

async fn serve(state: Arc<State>, viewing: Viewing, id: ConversationId, socket: WebSocket) {
    let user = viewing.user;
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
    let place = viewing.line;
    let link = (&state, &user, &id, &place);
    let (state, user, id, _) = link;
    let mut socket = socket;
    // The holder's screen is reconnecting: this tab is told at once who holds it, not after the wait (GW-I-502).
    if away {
        // Copied out first: the watch's read guard must not live across an await.
        let holder = *control.borrow();
        if socket.send(control_away(holder, viewer)).await.is_err() {
            return leave(state, user, id, viewer, PAGE_CLOSED).await;
        }
    }
    let Some(bridge) = first_bridge(link.3, paired).await else {
        leave(state, user, id, viewer, PAGE_CLOSED).await;
        return lost(link, socket).await;
    };
    let mut control = control;
    let mut filter = ClientFilter::new();
    // The holder is copied out first: the watch's read guard must not live across an await.
    let now = *control.borrow_and_update();
    // The last control frame this viewer was sent: a change that says nothing new to it (another viewer's late grant
    // settled) isn't sent again.
    let mut sent = self::control(now, viewer);
    if socket.send(sent.clone()).await.is_err() {
        SCREENS.with(id, super::viewers::Screen::bridge_closed);
        return leave(state, user, id, viewer, PAGE_CLOSED).await;
    }
    let mut bridge = bridge;
    let mut back = None;
    loop {
        let ended = relay(
            link,
            (socket, bridge),
            (viewer, &mut control),
            (&mut filter, &mut sent),
        )
        .await;
        SCREENS.with(id, super::viewers::Screen::bridge_closed);
        match ended {
            Relayed::PageGone => return leave(state, user, id, viewer, PAGE_CLOSED).await,
            Relayed::Close(socket, code, reason) => {
                leave(state, user, id, viewer, PAGE_CLOSED).await;
                return close(socket, code, reason).await;
            }
            Relayed::BridgeGone(page) => {
                let Some((page, again, now)) =
                    bridge_gone(link, page, viewer, (&mut filter, &mut control), &mut back).await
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
/// resumes; `None` once the viewer has left. `back` keeps, from one drop to the next, when the last wait was to end and
/// when the screen came back within it: a server that ends again before it settled doesn't begin the wait again, or one
/// that ends each time would hold the task for good.
async fn bridge_gone(
    link: Link<'_>,
    page: WebSocket,
    viewer: ViewerId,
    (filter, control): (&mut ClientFilter, &mut tokio::sync::watch::Receiver<Holder>),
    back: &mut Option<(tokio::time::Instant, tokio::time::Instant)>,
) -> Option<(WebSocket, WebSocket, Message)> {
    let (state, user, id, _) = link;
    let holds = SCREENS
        .with(id, |screen| screen.holds(viewer))
        .unwrap_or(false);
    if !holds {
        leave(state, user, id, viewer, PAGE_CLOSED).await;
        lost(link, page).await;
        return None;
    }
    SCREENS.with(id, |screen| screen.set_away(true));
    let now = tokio::time::Instant::now();
    let until = match back.take() {
        Some((until, since)) if since + settling() > now => until,
        _ => now + bridge_back(),
    };
    let waited = wait_for_bridge(link, page, viewer, (filter, control), until).await;
    SCREENS.with(id, |screen| screen.set_away(false));
    match waited {
        Waited::Resumed(resumed) => {
            let (mut page, again) = *resumed;
            *back = Some((until, tokio::time::Instant::now()));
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
                lost(link, *page).await;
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

/// Closes a viewer that lost its picture, and says why. A person switched off loses the sandbox too, and it may go
/// first: the page is told what it can act on, so whether they may still look is asked before the code is chosen.
async fn lost((state, _, id, line): Link<'_>, page: WebSocket) {
    if line.ended_by_now().await {
        return close(page, SIGNED_OUT.0, SIGNED_OUT.1).await;
    }
    close(page, 4409, unavailable(state, id).await).await;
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
    (state, user, id, line): Link<'_>,
    viewer: ViewerId,
    (socket, text): (&mut WebSocket, &str),
) -> Command {
    match text {
        r#"{"type":"take_over"}"# => {
            match SCREENS.take_over(id, viewer, Instant::now()) {
                Some(Ok(true)) => {
                    // A new Take over, on a sandbox that runs: nothing noted before it is its own.
                    cause::forget(id);
                    // From the press on, their sign-in doesn't run out.
                    let hold = line.hold();
                    SCREENS.with(id, |screen| screen.keep(viewer, hold));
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
    link: Link<'_>,
    (mut socket, mut bridge): (WebSocket, WebSocket),
    (viewer, holder): (ViewerId, &mut tokio::sync::watch::Receiver<Holder>),
    (filter, sent): (&mut ClientFilter, &mut Message),
) -> Relayed {
    let (_, _, id, place) = link;
    let ended = loop {
        let holds = SCREENS
            .with(id, |screen| screen.claims(viewer))
            .unwrap_or(false);
        // Before anything more goes either way.
        if place.is_over(holds) {
            break Relayed::Close(socket, SIGNED_OUT.0, SIGNED_OUT.1);
        }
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
                Some(Ok(Message::Text(text))) => match command(link, viewer, (&mut socket, &text)).await {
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
            () = place.over_holding(holds) => {}
            changed = holder.changed() => {
                if changed.is_err() {
                    break Relayed::PageGone;
                }
                let now = *holder.borrow_and_update();
                // The screen left this viewer: whatever it still had pressed is let go first.
                if !now.is(viewer)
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
    /// The runtime's next bridge came and the page's reader began anew: the relay goes on with it.
    Resumed(Box<(WebSocket, WebSocket)>),
    /// The Take over ended, so: the viewer's socket, if still open, to close.
    Ended(Option<Box<WebSocket>>, Ended),
}

/// The holder's bridge dropped (ADR-0039 section 6, amended 19 Dec 2026; GW-I-502). A sandbox's end the manager noted,
/// or a sandbox no longer running, ends the Take over at once with that cause. Otherwise the holder keeps its socket
/// and hold, is told the screen is reconnecting, and what it sends is dropped (it can't see what it would type into),
/// until the runtime's next bridge, at most until `deadline`. The other ends win as they would have meanwhile: the page
/// closing, Hand back, the sandbox's end or the person's access, a restart.
///
/// The page's reader begins anew on that bridge (WEB-E2E-204). The screen's protocol keeps state for a whole connection:
/// its compressed pictures go on from the ones before, and the old bridge may have dropped in the middle of one. Joined
/// to the old reader, the new server's first picture couldn't be read, the page dropped its socket, and the Take over
/// ended with it.
async fn wait_for_bridge(
    link: Link<'_>,
    mut page: WebSocket,
    viewer: ViewerId,
    (filter, holder): (&mut ClientFilter, &mut tokio::sync::watch::Receiver<Holder>),
    mut deadline: tokio::time::Instant,
) -> Waited {
    let (state, _, id, place) = link;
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
    let mut next = std::pin::pin!(next_bridge(id, viewer));
    let mut back: Option<(Coming<'_>, Bytes)> = None;
    let mut tick = tokio::time::interval(WAIT_TICK);
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => {
                return Waited::Ended(Some(Box::new(page)), (ScreenEnded::BridgeLost, None));
            }
            () = state.cancel.cancelled() => return Waited::Ended(None, PAGE_CLOSED),
            () = place.over_holding(true) => return Waited::Ended(Some(Box::new(page)), PAGE_CLOSED),
            from_page = page.recv() => match from_page {
                Some(Ok(Message::Text(text))) if text.as_str() == SCREEN_READY => {
                    // Unasked, it changes nothing.
                    let Some((mut coming, words)) = back.take() else { continue };
                    if page.send(Message::Binary(words)).await.is_err() {
                        return Waited::Ended(None, PAGE_CLOSED);
                    }
                    if let Some(bridge) = coming.0.take() {
                        // Its handshake comes first, as on a socket of its own.
                        *filter = ClientFilter::new();
                        return Waited::Resumed(Box::new((page, bridge)));
                    }
                }
                // Framed and judged as ever, then dropped: nothing typed during the wait is ever sent.
                Some(Ok(Message::Binary(bytes))) => {
                    if filter.feed(&bytes, false, Instant::now()).is_err() {
                        let _ = page
                            .send(Message::Close(Some(CloseFrame { code: 1008, reason: "invalid_frame".into() })))
                            .await;
                        return Waited::Ended(None, PAGE_CLOSED);
                    }
                }
                Some(Ok(Message::Text(text))) => match command(link, viewer, (&mut page, &text)).await {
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
            came = &mut next, if back.is_none() => {
                let Some(came) = came else {
                    return Waited::Ended(Some(Box::new(page)), (ScreenEnded::BridgeLost, None));
                };
                // One that drops from here on is found when the relay goes on, and waited for again.
                back = Some(came);
                if page.send(Message::Text(SCREEN_BACK.into())).await.is_err() {
                    return Waited::Ended(None, PAGE_CLOSED);
                }
                // The page may be in the background: it has the rest of the wait, or a little longer.
                deadline = deadline.max(tokio::time::Instant::now() + settling());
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

/// A new bridge that isn't the page's yet: let go, however the wait ends, it no longer counts as the screen's.
struct Coming<'a>(Option<WebSocket>, &'a ConversationId);

impl Coming<'_> {
    /// What the server behind it says first; `None` when it closes without a word.
    async fn words(&mut self) -> Option<Bytes> {
        loop {
            match self.0.as_mut()?.recv().await? {
                Ok(Message::Binary(words)) => return Some(words),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }
}

impl Drop for Coming<'_> {
    fn drop(&mut self) {
        if self.0.is_some() {
            SCREENS.with(self.1, super::viewers::Screen::bridge_closed);
        }
    }
}

/// The runtime's next bridge with a VNC server behind it, and that server's first words. The runtime opens its bridge
/// before it reaches the server, so while that one is away its bridges come and close at once, without a word: the page
/// isn't told of those, and they don't begin its wait again. `None` when the task's screen is gone.
async fn next_bridge(id: &ConversationId, viewer: ViewerId) -> Option<(Coming<'_>, Bytes)> {
    loop {
        let paired = SCREENS.with(id, |screen| screen.ask(viewer))?;
        // A dial that was taken but never became a bridge is none.
        if let Ok(Some(bridge)) = paired.await.map(super::bridge::Lent::accept) {
            let mut coming = Coming(Some(bridge), id);
            if let Ok(Some(words)) = tokio::time::timeout(settling(), coming.words()).await {
                return Some((coming, words));
            }
        }
        // The runtime dials again at once: no faster than this while its server is away.
        tokio::time::sleep(WAIT_TICK).await;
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

async fn sleep_until(due: Option<Instant>) {
    if let Some(due) = due {
        tokio::time::sleep_until(due.into()).await;
    }
}
