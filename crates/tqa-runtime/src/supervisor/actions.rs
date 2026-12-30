//! Registration and action decisions run only in the supervisor task.
use super::Supervisor;
use crate::{
    RuntimeError, RuntimeExit,
    link::{self, LinkEvent},
    session::Session,
};
use tokio_util::sync::CancellationToken;
use tqa_core::UserTurn;
use tqa_types::{ClientFrame, ErrorCode, Seq, ServerFrame};

impl Supervisor {
    pub(super) async fn action(
        &mut self,
        action: LinkEvent,
        shutdown: &CancellationToken,
    ) -> Result<Option<RuntimeExit>, RuntimeError> {
        match action {
            LinkEvent::Register {
                session,
                watermark,
                ready,
            } => {
                let result = self.register(session, watermark, shutdown).await;
                let failure = result.as_ref().err().cloned();
                // The peer can disconnect while the history request is in progress.
                if ready.send(result).is_err() {
                    tracing::debug!("registration peer disconnected before replay");
                }
                if let Some(error) = failure {
                    return Err(error);
                }
            }
            LinkEvent::Action(ClientFrame::UserMessage {
                lead_brief,
                team_wake,
                channel_wake,
                origin,
                text,
                attachments,
                host_keys,
                left_out,
            }) => {
                let turn = UserTurn {
                    text,
                    attachments,
                    lead_brief: lead_brief.map(Box::new),
                    team_wake,
                    channel_wake,
                    origin,
                    left_out,
                };
                // The run's host keys go only to that run's processes and prompt (ADR-0037 §3).
                if self.bootstrap_idle && self.pending_message.is_none() {
                    self.pending_message = Some((turn, host_keys));
                } else if !self.bootstrap_idle && self.runs.is_empty() {
                    self.start(Some(turn), host_keys).await?;
                } else {
                    self.error(ErrorCode::Busy, "a run is already active", true);
                }
            }
            LinkEvent::Action(ClientFrame::SessionUpdate {
                route,
                fallback_routes,
            }) => {
                let session = self.session.as_mut().ok_or(RuntimeError::Worker)?;
                session.route = route;
                session.fallback_routes = fallback_routes;
            }
            LinkEvent::Action(ClientFrame::RunCancel { run_id }) => {
                if self.active.as_ref() == Some(&run_id) {
                    self.cancel.cancel();
                } else {
                    tracing::debug!("ignored cancellation for an inactive run");
                }
            }
            LinkEvent::Action(ClientFrame::WorkspaceRequest { request_id, op }) => {
                self.workspace.request(request_id, op);
            }
            LinkEvent::Action(ClientFrame::WorkspaceCancel { request_id }) => {
                self.workspace.cancel(request_id);
            }
            // The store's answer to a screenshot upload; one nobody waits for any more is ignored (ADR-0039 §9).
            LinkEvent::Action(ClientFrame::ScreenStored { id, ok, reason }) => {
                self.services.screen_store.answered(&id, ok, reason);
            }
            LinkEvent::Action(ClientFrame::ScreenSignOut {}) => self.screen_sign_out().await,
            LinkEvent::Action(ClientFrame::ScreenKeepSignIn { on }) => {
                self.screen_keep_sign_in(on).await;
            }
            // The person's Stop watchers (ADR-0042).
            LinkEvent::Action(ClientFrame::WatchersStop {}) => self.watching.stop_for_person(),
            LinkEvent::Action(_) => self.error(
                ErrorCode::InvalidFrame,
                "this action is not supported on the runtime link",
                false,
            ),
        }
        Ok(None)
    }
    /// The desktop browser's profile: `/run/tqa-browser/profile`, or a test's own directory.
    #[cfg_attr(
        not(feature = "testing"),
        expect(
            clippy::unused_self,
            reason = "only a test's own profile directory is read from the supervisor"
        )
    )]
    fn browser_profile(&self) -> std::path::PathBuf {
        #[cfg(feature = "testing")]
        if let Some(path) = self
            .testing
            .browser_profile
            .lock()
            .ok()
            .and_then(|path| path.clone())
        {
            return path;
        }
        tqa_tools::builtin::computer::cdp::profile_dir()
    }

    /// A run of a desktop session has ended (ADR-0039 section 6, amended 10 Dec 2026, RT-I-070): the browser and its
    /// profile stay as the run left them, so a page the agent left open for the person (music playing, a form filled
    /// in) is still there, and the gateway is told the reset kept them (`screen.reset` with `kept`), so a waiting Take
    /// over goes ahead (RT-I-051). A sign-in lasts while the sandbox runs, until Sign out everywhere or the switch
    /// turned off. Two ends still empty the browser, unless the task keeps its sign-in: the first since this runtime
    /// started (its session's start), and that of a run during which the task stopped keeping its sign-in.
    pub(super) async fn signed_out_after_run(&mut self) {
        if !self.desktop() {
            return;
        }
        let session_start = std::mem::take(&mut self.session_start_reset);
        let release_due = std::mem::take(&mut self.release_at_run_end);
        let release = (session_start || release_due) && !self.keeps_sign_in();
        if !release {
            // The browser is checked, and started again if it died during the run, before anyone types into it
            // (the review of 15 Nov 2026): `ready` says what it found, as the wipe path's does. A browser started
            // again here takes the focus, so the window the run left in front is brought back (RT-I-066): a blank
            // browser never covers what the agent left for the person.
            let own = self.services.cleanup.supervised().spared_browser();
            let front = if own.is_some_and(|pid| !crate::desktop::exited(pid)) {
                None
            } else {
                let x = tqa_tools::builtin::computer::x11::XDo::new(std::sync::Arc::new(
                    tqa_tools::builtin::computer::x11::Process,
                ));
                let before = x.active().await.ok().flatten();
                Some((x, before))
            };
            let ready = self.reopen_browser().await;
            if let Some((x, before)) = front {
                let own = own.and_then(|pid| u32::try_from(pid).ok());
                crate::desktop::front_again(&x, before.as_ref(), own).await;
            }
            self.control(ServerFrame::ScreenReset {
                ok: true,
                ready,
                kept: true,
            });
            return;
        }
        // The window the run left in front, and the desktop's own browser then: the reopened browser takes the focus,
        // and the front goes back to another window that had it (RT-I-066).
        let x = tqa_tools::builtin::computer::x11::XDo::new(std::sync::Arc::new(
            tqa_tools::builtin::computer::x11::Process,
        ));
        let before = x.active().await.ok().flatten();
        let own = self
            .services
            .cleanup
            .supervised()
            .spared_browser()
            .and_then(|pid| u32::try_from(pid).ok());
        let (ok, ready) = match crate::desktop::sign_out(
            &self.services.desktop,
            &self.browser_profile(),
            crate::desktop::RELEASE_WAIT,
            &self.services.cleanup.supervised(),
        )
        .await
        {
            Ok(()) => {
                let ready = self.reopen_browser().await;
                crate::desktop::front_again(&x, before.as_ref(), own).await;
                (true, ready)
            }
            Err(reason) => {
                tracing::warn!(
                    ?reason,
                    "desktop: the browser's profile wasn't emptied after the run"
                );
                // Still due: the next run's end tries again, as every run's end did before 18.4.0.
                self.release_at_run_end = true;
                (false, false)
            }
        };
        self.control(ServerFrame::ScreenReset {
            ok,
            ready,
            kept: false,
        });
    }

    /// A session that starts by resuming an interrupted run has no idle first end to empty the browser at, and that
    /// run's end must keep what the run left (RT-I-070). So the session's start empties the profile here, before the
    /// run goes on: a runtime's restart starts signed out, unless the task keeps its sign-in. A failure leaves the
    /// release due at that run's end.
    async fn emptied_before_a_resumed_run(&mut self) {
        if !self.desktop() || !std::mem::take(&mut self.session_start_reset) || self.keeps_sign_in()
        {
            return;
        }
        if let Err(reason) = crate::desktop::sign_out(
            &self.services.desktop,
            &self.browser_profile(),
            crate::desktop::RELEASE_WAIT,
            &self.services.cleanup.supervised(),
        )
        .await
        {
            tracing::warn!(
                ?reason,
                "desktop: the browser's profile wasn't emptied before the resumed run"
            );
            self.release_at_run_end = true;
        }
    }

    /// Whether the task keeps the desktop browser's sign-in across runs (`session.config`'s `keep_sign_in`, changed by
    /// `screen.keep_sign_in`).
    fn keeps_sign_in(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.keep_sign_in)
    }

    /// The task's switch changed (revision 15, ADR-0039 section 6, amended for 18.0 and on 10 Dec 2026). Off with no
    /// run going, the profile is emptied at once and the browser started again, announced as a run's end reset is; off
    /// during a run, that run's end does it (RT-I-070); on, nothing happens, and a release still due is dropped.
    async fn screen_keep_sign_in(&mut self, on: bool) {
        if let Some(session) = self.session.as_mut() {
            session.keep_sign_in = on;
        }
        if on || !self.desktop() {
            self.release_at_run_end = false;
            return;
        }
        if !self.runs.is_empty() {
            self.release_at_run_end = true;
            return;
        }
        let (ok, ready) = match crate::desktop::sign_out(
            &self.services.desktop,
            &self.browser_profile(),
            crate::desktop::RELEASE_WAIT,
            &self.services.cleanup.supervised(),
        )
        .await
        {
            Ok(()) => (true, self.reopen_browser().await),
            Err(reason) => {
                tracing::warn!(
                    ?reason,
                    "desktop: the browser's profile wasn't emptied when the task stopped keeping its sign-in"
                );
                // Still due: the next run's end tries again.
                self.release_at_run_end = true;
                (false, false)
            }
        };
        self.control(ServerFrame::ScreenReset {
            ok,
            ready,
            kept: false,
        });
    }

    /// Whether this session's environment declares the desktop.
    fn desktop(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| crate::screen_bridge::wanted(&session.environment))
    }

    /// The browser started again, blank, on the emptied profile (ADR-0039 section 6), so a Take over finds it.
    async fn reopen_browser(&self) -> bool {
        let host_ca = self.session.as_ref().and_then(|it| it.host_ca.clone());
        if let Err(error) = self.services.trusted(host_ca, &self.run_shutdown).await {
            tracing::warn!(%error, "desktop: the bundle with the install CA wasn't written");
        }
        #[cfg(feature = "testing")]
        if let Some(profile) = self
            .testing
            .browser_profile
            .lock()
            .ok()
            .and_then(|path| path.clone())
        {
            if let Err(error) = std::fs::create_dir_all(&profile) {
                tracing::warn!(%error, "testing: the profile directory wasn't made");
            }
            let wait = self
                .testing
                .browser_reopen_ms
                .load(std::sync::atomic::Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
            self.testing
                .browser_reopened
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return !self
                .testing
                .browser_not_ready
                .load(std::sync::atomic::Ordering::SeqCst);
        }
        crate::desktop::reopen(&self.services.desktop, &self.services.cleanup.supervised()).await
    }

    /// Sign out everywhere (ADR-0039 section 6): sent only with no run active; one still going is in use.
    async fn screen_sign_out(&mut self) {
        let result = if self.runs.is_empty() {
            crate::desktop::sign_out(
                &self.services.desktop,
                &self.browser_profile(),
                crate::desktop::RELEASE_WAIT,
                &self.services.cleanup.supervised(),
            )
            .await
        } else {
            Err(tqa_types::SignOutFailure::ProfileInUse)
        };
        // Answered once the browser has started again, with whether it is ready for a person's keys, as a run's end
        // reset is (RT-I-056): answered first, a Take over right after was granted plain over a desktop with no browser
        // yet. A failed sign-out left the browser as it was, and reopening finds it up.
        let ready = !self.desktop() || self.reopen_browser().await;
        self.control(ServerFrame::ScreenSignOutDone {
            ok: result.is_ok(),
            reason: result.err(),
            ready,
        });
    }
    async fn register(
        &mut self,
        session: Session,
        watermark: Seq,
        shutdown: &CancellationToken,
    ) -> Result<(), RuntimeError> {
        if let Some(current) = &mut self.session {
            current.compare_frozen(&session)?;
            self.services.journal.register(watermark).await?;
            let (watchers, revision) = (session.watchers, session.gateway_revision);
            self.services.sized_history.store(
                session.sized_history(),
                std::sync::atomic::Ordering::Relaxed,
            );
            let released = current.registered_again(session);
            self.watching.watchers.allow(watchers);
            self.watching.registered(revision);
            // The sign-in switch turned off while the link was down: the gateway couldn't say it then, so the redial
            // does, and it is acted on as `screen.keep_sign_in` is (RT-I-085). Only the change: a switch off before and
            // after leaves the browser alone, as a sign-in may be under way in a Take over.
            if released {
                self.screen_keep_sign_in(false).await;
            }
            return Ok(());
        }
        if session.protocol != 1 {
            return Err(RuntimeError::Frame);
        }
        self.services.sized_history.store(
            session.sized_history(),
            std::sync::atomic::Ordering::Relaxed,
        );
        let first_page = self.services.journal.register(watermark).await?;
        let tail = self.load_tail(first_page).await?;
        let pages = link::history::Pages::new(
            &self.services.config,
            self.services.limits,
            &self.services.time,
            shutdown,
            session.sized_history(),
        )?;
        let stored = link::history::load(&pages, watermark).await?;
        self.joined(stored, tail, watermark)?;
        self.environment(&session.environment, shutdown).await?;
        // The watchers' notices go to the journal from now on, after the environment's (ADR-0042).
        self.watching.forward();
        // A desktop session's screen bridge dials beside the link from its first registration; the environment is
        // frozen for the session, so it starts once (ADR-0039 section 5, RT-I-045).
        if crate::screen_bridge::wanted(&session.environment) && self.screen.is_empty() {
            self.screen.spawn(
                crate::screen_bridge::ScreenBridge {
                    config: self.services.config.clone(),
                    pace: crate::screen_bridge::Pace::default(),
                    vnc: crate::screen_bridge::VNC,
                    jitter: Box::new(tqa_llm::ThreadRngJitter),
                    shutdown: self.link_shutdown.child_token(),
                    ready: crate::screen_bridge::ready_file(),
                }
                .run(),
            );
        }
        self.bootstrap_idle = matches!(
            tqa_context::resume_point(self.history.frames()).map_err(|_| RuntimeError::History)?,
            tqa_context::ResumePoint::Idle { .. }
        );
        // A run interrupted by the runtime's restart resumes with its keys, newly minted for this sandbox (GW-I-165).
        let host_keys = session.run_host_keys.clone();
        // Watchers only when the session says they may wake the task (ADR-0042; review of #270, F4, F10).
        self.watching.watchers.allow(session.watchers);
        self.watching.registered(session.gateway_revision);
        // A Desktop's watchers get its display (ADR-0042).
        self.watching.desktop.store(
            crate::screen_bridge::wanted(&session.environment),
            std::sync::atomic::Ordering::Relaxed,
        );
        self.session = Some(session);
        if !self.bootstrap_idle {
            self.emptied_before_a_resumed_run().await;
        }
        self.start(None, host_keys).await?;
        tracing::info!("runtime session registered");
        Ok(())
    }
    /// The history as it was loaded, and behind it what the gateway hasn't stored yet.
    fn joined(
        &mut self,
        mut stored: crate::history::Kept,
        tail: Vec<(Seq, ServerFrame)>,
        watermark: Seq,
    ) -> Result<(), RuntimeError> {
        let loaded = stored.take();
        let count = loaded.len();
        let mut merged = crate::merge_history(loaded, tail, watermark)?;
        let unsent = merged.split_off(count);
        self.last = crate::history::before(&merged);
        for frame in &merged {
            self.follow(frame)?;
        }
        stored.give_back(merged)?;
        self.history = stored;
        unsent.into_iter().try_for_each(|frame| self.record(frame))
    }
    async fn load_tail(
        &self,
        mut page: Vec<(Seq, ServerFrame)>,
    ) -> Result<Vec<(Seq, ServerFrame)>, RuntimeError> {
        let mut records = Vec::new();
        let mut bytes = 0_usize;
        while let Some((cursor, _)) = page.last() {
            let cursor = *cursor;
            for record in page {
                bytes = self.check_tail_bound(&record.1, records.len(), bytes)?;
                records.push(record);
            }
            page = self.services.journal.records_after(cursor).await?;
        }
        Ok(records)
    }
    fn check_tail_bound(
        &self,
        frame: &ServerFrame,
        records: usize,
        bytes: usize,
    ) -> Result<usize, RuntimeError> {
        let bytes = bytes.saturating_add(
            serde_json::to_vec(frame)
                .map_err(|_| RuntimeError::Frame)?
                .len(),
        );
        if records >= self.services.limits.history_frames
            || bytes > self.services.limits.history_bytes
        {
            return Err(RuntimeError::HistoryFull);
        }
        Ok(bytes)
    }
    pub(super) fn error(&self, code: ErrorCode, message: &str, retryable: bool) {
        self.control(ServerFrame::Error {
            target: None,
            seq: None,
            code,
            message: message.into(),
            retryable,
            cause: None,
        });
    }
}
