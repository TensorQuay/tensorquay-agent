//! SEC-059's runtime half (ADR-0039 section 6, amended 10 Dec 2026): a run's end leaves the desktop browser and its
//! profile as the run left them, so a page the agent left open and a sign-in last across runs while the sandbox runs.
//! The session's start still empties the profile (a runtime restart starts signed out), Sign out everywhere still does,
//! and so does the end of a run during which the task stopped keeping its sign-in. After each of those the runtime
//! starts its browser again, blank, on the emptied profile, so a Take over always finds the runtime's own browser.
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use support::*;
use tqa_testkit::{Script, Scripted};
use tqa_types::ClientFrame;

fn desktop_session() -> Result<ClientFrame, Box<dyn std::error::Error>> {
    let mut value = serde_json::to_value(session()?)?;
    value["environment"] = json!({
        "template": "desktop", "digest": format!("sha256:{}", "a".repeat(64)),
        "capabilities": ["shell", "python", "node", "build", "browser", "desktop"],
    });
    Ok(ClientFrame::parse(&serde_json::to_vec(&value)?)?)
}

// TEST: SEC-059
// TEST: RT-I-070
/// A run's end keeps the browser and its sign-in (ADR-0039 section 6, amended 10 Dec 2026): with no switch, a sign-in
/// made during a Take over is still in the profile after the run that follows it and after the next, each end said
/// with `kept` once the browser was checked; Sign out everywhere still empties it.
#[tokio::test]
async fn rt_i_070_a_run_end_keeps_the_browser_and_its_sign_in() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let cookies = profile.join("Default").join("Cookies");
    let f = Fixture::new(vec![answer(), answer()]).await?;
    f.gateway.set_session(desktop_session()?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    // The session's start leaves the browser open, blank, on an empty profile: what a Take over finds.
    signed_in_by_hand(&reopened, 1, &profile, &cookies).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    // The run's end kept the sign-in: the browser was checked (the test's stand-in counts a check as a start), never
    // the profile emptied, and the gateway told `kept`.
    wait_for(|| reopened.load(Ordering::SeqCst) == 2).await?;
    frames_counted(&f, 1, kept_reset).await?;
    assert!(
        cookies.is_file(),
        "the sign-in is still there after the run"
    );
    // The next run's end keeps it too.
    f.gateway.send(user()).await?;
    frames_counted(&f, 2, |frame| is_event(frame, "run.completed")).await?;
    frames_counted(&f, 2, kept_reset).await?;
    assert!(cookies.is_file(), "and after the run after it");
    assert_eq!(
        reopened.load(Ordering::SeqCst),
        3,
        "checked at each run's end"
    );
    // Sign out everywhere still empties it, and the browser starts again blank.
    f.gateway.send(ClientFrame::ScreenSignOut {}).await?;
    frames_counted(&f, 1, |frame| {
        matches!(
            frame,
            tqa_types::ServerFrame::ScreenSignOutDone { ok: true, .. }
        )
    })
    .await?;
    blank(&reopened, 4, &profile).await?;
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-130
/// The browser starts with the session, before any run, and reads whom to trust as it starts: the install CA's policy is
/// there by then. Written with the first run, it came a second too late (seen on the real stack on 28 Dec 2026).
#[tokio::test]
async fn rt_i_130_the_browsers_policy_is_there_before_the_browser_starts() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let f = Fixture::new(vec![]).await?;
    let mut session = serde_json::to_value(desktop_session()?)?;
    session["host_ca"] = json!("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n");
    f.gateway
        .set_session(ClientFrame::parse(&serde_json::to_vec(&session)?)?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile);
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    wait_for(|| reopened.load(Ordering::SeqCst) == 1).await?;
    let policy = f.directory.path().join("state").join("browser-policy.json");
    let policy = std::fs::read_to_string(policy);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    assert_eq!(policy?, r#"{"CACertificates":["AAAA"]}"#);
    Ok(())
}

// TEST: RT-I-070
/// The switch turned off while a run goes on (ADR-0039 section 6, amended 10 Dec 2026): that run's end empties the
/// browser, announced as a clean reset, the one run's end that does; the next run's end keeps again.
#[tokio::test]
async fn rt_i_070_the_switch_turned_off_during_a_run_empties_at_that_runs_end() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let cookies = profile.join("Default").join("Cookies");
    // The first run waits in a command long enough for the switch to be turned off during it.
    let waits = Script::new(vec![Scripted::ToolCall {
        name: "shell".into(),
        arguments_json: json!({ "command": "sleep 2" }).to_string(),
        split_into: 1,
    }]);
    let f = Fixture::new(vec![waits, answer(), answer()]).await?;
    let mut session = serde_json::to_value(desktop_session()?)?;
    session["keep_sign_in"] = json!(true);
    f.gateway
        .set_session(ClientFrame::parse(&serde_json::to_vec(&session)?)?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    // The switch is on from the start: the session's start kept the profile (one kept reset) and checked the browser.
    signed_in_by_hand(&reopened, 1, &profile, &cookies).await?;
    f.gateway.send(user()).await?;
    frames_counted(&f, 1, |frame| is_event(frame, "run.started")).await?;
    f.gateway
        .send(ClientFrame::ScreenKeepSignIn { on: false })
        .await?;
    f.wait_event("run.completed").await?;
    // That run's end emptied the profile and started the browser again, said as a clean reset (not kept).
    blank(&reopened, 2, &profile).await?;
    frames_counted(&f, 1, |frame| clean_reset(frame) && !kept_reset(frame)).await?;
    // The next run's end keeps, as every run's end does.
    signed_in_by_hand(&reopened, 2, &profile, &cookies).await?;
    f.gateway.send(user()).await?;
    frames_counted(&f, 2, |frame| is_event(frame, "run.completed")).await?;
    frames_counted(&f, 2, kept_reset).await?;
    assert!(
        cookies.is_file(),
        "the run after the release kept the sign-in"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

/// Once the browser has started `starts` times, it is open on an empty profile.
async fn blank(reopened: &AtomicUsize, starts: usize, profile: &std::path::Path) -> TestResult {
    wait_for(|| reopened.load(Ordering::SeqCst) == starts).await?;
    assert!(profile.is_dir(), "the browser started again on its profile");
    assert_eq!(
        std::fs::read_dir(profile)?.count(),
        0,
        "the profile it started on is empty"
    );
    Ok(())
}

/// The person signs in during a Take over, with no run going, in the browser the runtime left open.
async fn signed_in_by_hand(
    reopened: &AtomicUsize,
    starts: usize,
    profile: &std::path::Path,
    cookies: &std::path::Path,
) -> TestResult {
    blank(reopened, starts, profile).await?;
    std::fs::create_dir_all(cookies.parent().ok_or("parent")?)?;
    std::fs::write(cookies, b"session=signed-in-during-take-over")?;
    Ok(())
}

// TEST: GW-I-222
// TEST: SEC-059
#[tokio::test]
async fn gw_i_222_sign_out_everywhere_empties_the_profile_and_starts_the_browser_blank()
-> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let cookies = profile.join("Default").join("Cookies");
    let f = Fixture::new(vec![]).await?;
    f.gateway.set_session(desktop_session()?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    signed_in_by_hand(&reopened, 1, &profile, &cookies).await?;
    f.gateway.send(ClientFrame::ScreenSignOut {}).await?;
    wait_for(|| {
        f.gateway.frames().iter().any(|frame| {
            matches!(
                frame,
                tqa_types::ServerFrame::ScreenSignOutDone { ok: true, .. }
            )
        })
    })
    .await?;
    // Every sign-in is gone, and the browser is open again, blank.
    blank(&reopened, 2, &profile).await?;
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-056
/// Sign out everywhere answers once the browser has started again, and says whether it is ready for a person's keys,
/// as a run's end reset does (RT-I-055). Before, it answered first and started the browser after, so a Take over right
/// after it was granted plain control over a desktop with no browser yet (found before 17.0).
#[tokio::test]
async fn rt_i_056_sign_out_everywhere_answers_after_the_browser_is_back_with_its_ready()
-> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let cookies = profile.join("Default").join("Cookies");
    let f = Fixture::new(vec![]).await?;
    f.gateway.set_session(desktop_session()?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    // A slow start whose window never takes the focus.
    testing.browser_reopen_ms.store(300, Ordering::SeqCst);
    let not_ready = testing.browser_not_ready.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    signed_in_by_hand(&reopened, 1, &profile, &cookies).await?;
    not_ready.store(true, Ordering::SeqCst);
    f.gateway.send(ClientFrame::ScreenSignOut {}).await?;
    let answer = || {
        f.gateway.frames().iter().find_map(|frame| {
            matches!(frame, tqa_types::ServerFrame::ScreenSignOutDone { .. })
                .then(|| serde_json::to_value(frame).ok())
                .flatten()
        })
    };
    wait_for(|| answer().is_some()).await?;
    assert_eq!(
        reopened.load(Ordering::SeqCst),
        2,
        "the answer came before the browser started again"
    );
    let answer = answer().ok_or("no answer")?;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(
        answer["ready"], false,
        "a browser not back in time is said: {answer}"
    );
    blank(&reopened, 2, &profile).await?;
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-051
#[tokio::test]
async fn rt_i_051_a_desktop_run_end_reset_is_announced_once_it_is_over() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let f = Fixture::new(vec![answer()]).await?;
    f.gateway.set_session(desktop_session()?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    blank(&reopened, 1, &profile).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    // The run's reset is announced after its end, once the browser has been checked (kept since 18.4.0). (The
    // session's bootstrap ends like a run, so a reset, the session start's emptying one, may come before the run too.)
    let after_end = || {
        let frames = f.gateway.frames();
        let ended = frames.iter().position(|frame| {
            matches!(frame, tqa_types::ServerFrame::Event { event, .. } if event_name(event) == "run.completed")
        });
        ended.map_or(0, |ended| {
            frames[ended..]
                .iter()
                .filter(|frame| clean_reset(frame))
                .count()
        })
    };
    wait_for(|| after_end() == 1).await?;
    let resets = f
        .gateway
        .frames()
        .iter()
        .filter(|frame| clean_reset(frame))
        .count();
    // Each reset went once the browser was started again or checked (the session's first start is its bootstrap's
    // reset).
    assert_eq!(reopened.load(Ordering::SeqCst), resets);
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

/// Waits until `count` frames of the gateway's record satisfy `which`.
async fn frames_counted(
    f: &Fixture,
    count: usize,
    which: impl Fn(&tqa_types::ServerFrame) -> bool,
) -> TestResult {
    wait_for(|| {
        f.gateway
            .frames()
            .iter()
            .filter(|frame| which(frame))
            .count()
            == count
    })
    .await
}

/// Whether `frame` is the event `name`.
fn is_event(frame: &tqa_types::ServerFrame, name: &str) -> bool {
    matches!(frame, tqa_types::ServerFrame::Event { event, .. } if event_name(event) == name)
}

// TEST: RT-I-060
/// A desktop sign-in kept for a whole task (ADR-0039 section 6, amended for 18.0; PRD item 24): with the task's switch
/// on, a run's end leaves the profile and the browser as they are and says so (`screen.reset` with `kept`); switched off
/// between runs, the profile is emptied at once and the browser started again, as a run's end does; Sign out everywhere
/// still empties it with the switch on.
#[tokio::test]
async fn rt_i_060_a_task_that_keeps_its_sign_in_keeps_the_profile_at_a_run_end() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let cookies = profile.join("Default").join("Cookies");
    let f = Fixture::new(vec![answer(), answer()]).await?;
    let mut session = serde_json::to_value(desktop_session()?)?;
    session["keep_sign_in"] = json!(true);
    f.gateway
        .set_session(ClientFrame::parse(&serde_json::to_vec(&session)?)?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    signed_in_by_hand(&reopened, 1, &profile, &cookies).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    // The run's end kept the sign-in: said with ok and ready (the session's bootstrap ends like a run, so one kept reset
    // came before this run too); the profile was not emptied, and the browser was checked (the test's stand-in counts
    // a check as a start), never the profile.
    wait_for(|| reopened.load(Ordering::SeqCst) == 2).await?;
    frames_counted(&f, 2, kept_reset).await?;
    assert!(cookies.is_file(), "the sign-in is still in the profile");
    // Off between runs: emptied at once, the browser started again, announced as a run's end reset is.
    f.gateway
        .send(ClientFrame::ScreenKeepSignIn { on: false })
        .await?;
    blank(&reopened, 3, &profile).await?;
    frames_counted(&f, 1, |frame| clean_reset(frame) && !kept_reset(frame)).await?;
    // On again, a sign-in, then Sign out everywhere: the switch doesn't stand in its way.
    f.gateway
        .send(ClientFrame::ScreenKeepSignIn { on: true })
        .await?;
    signed_in_by_hand(&reopened, 3, &profile, &cookies).await?;
    f.gateway.send(ClientFrame::ScreenSignOut {}).await?;
    frames_counted(&f, 1, |frame| {
        matches!(
            frame,
            tqa_types::ServerFrame::ScreenSignOutDone { ok: true, .. }
        )
    })
    .await?;
    blank(&reopened, 4, &profile).await?;
    // The next run's end keeps again: the switch is still on.
    signed_in_by_hand(&reopened, 4, &profile, &cookies).await?;
    f.gateway.send(user()).await?;
    frames_counted(&f, 2, |frame| is_event(frame, "run.completed")).await?;
    frames_counted(&f, 3, kept_reset).await?;
    assert!(
        cookies.is_file(),
        "the second run's end kept the sign-in too"
    );
    assert_eq!(
        reopened.load(Ordering::SeqCst),
        5,
        "checked again at the second run's end"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-060
/// A browser that died during a kept run: the run's end finds it gone, starts it again, and says `ready` from that;
/// one that doesn't come back is said not ready, so a waiting Take over isn't granted onto a dead browser.
#[tokio::test]
async fn rt_i_060_a_kept_reset_says_ready_only_when_the_browser_is() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let f = Fixture::new(vec![answer()]).await?;
    let mut session = serde_json::to_value(desktop_session()?)?;
    session["keep_sign_in"] = json!(true);
    f.gateway
        .set_session(ClientFrame::parse(&serde_json::to_vec(&session)?)?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    let not_ready = testing.browser_not_ready.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    blank(&reopened, 1, &profile).await?;
    // The browser won't take a person's keys when the run ends (it died, and its restart didn't make it in time).
    not_ready.store(true, Ordering::SeqCst);
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    wait_for(|| {
        f.gateway.frames().iter().any(|frame| {
            matches!(
                frame,
                tqa_types::ServerFrame::ScreenReset {
                    ok: true,
                    ready: false,
                    kept: true
                }
            )
        })
    })
    .await?;
    assert_eq!(
        reopened.load(Ordering::SeqCst),
        2,
        "the browser was started again"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

/// A run-end reset that kept the profile, as the task's switch asks.
fn kept_reset(frame: &tqa_types::ServerFrame) -> bool {
    matches!(
        frame,
        tqa_types::ServerFrame::ScreenReset {
            ok: true,
            ready: true,
            kept: true
        }
    )
}

/// A run-end reset that emptied the profile.
fn clean_reset(frame: &tqa_types::ServerFrame) -> bool {
    matches!(frame, tqa_types::ServerFrame::ScreenReset { ok: true, .. })
}

/// The desktop session with the task's switch at `on`.
fn kept(on: bool) -> Result<ClientFrame, Box<dyn std::error::Error>> {
    let mut session = serde_json::to_value(desktop_session()?)?;
    session["keep_sign_in"] = json!(on);
    Ok(ClientFrame::parse(&serde_json::to_vec(&session)?)?)
}

/// The link drops and the runtime dials again after its first wait (RT-I-014's way): its next registration.
async fn redialled(f: &Fixture, registrations: usize) -> TestResult {
    f.gateway.disconnect();
    let delay = std::time::Duration::from_millis(125);
    wait_for(|| f.sleeper.pending_durations().contains(&delay)).await?;
    f.clock.advance(delay)?;
    f.gateway.wait_for_registrations(registrations).await?;
    Ok(())
}

/// A fixture with the browser's profile in a directory of its own; the browser's starts counted.
struct Browser {
    _directory: tempfile::TempDir,
    profile: std::path::PathBuf,
    cookies: std::path::PathBuf,
}

fn browser() -> Result<(Browser, tqa_runtime::testing::TestingHooks), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let profile = directory.path().join("profile");
    let cookies = profile.join("Default").join("Cookies");
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    Ok((
        Browser {
            _directory: directory,
            profile,
            cookies,
        },
        testing,
    ))
}

// TEST: RT-I-085
/// The switch turned off while the link was down, with no run going: the gateway couldn't tell the runtime, and the
/// redial's session says it. The runtime acts on the change as on `screen.keep_sign_in`: the profile emptied at once
/// and the browser started again blank, said as a clean reset; the next run's end keeps, as every run's end does.
#[tokio::test]
async fn rt_i_085_the_switch_turned_off_while_the_link_was_down_empties_at_the_redial() -> TestResult
{
    let f = Fixture::new(vec![answer()]).await?;
    f.gateway.set_session(kept(true)?)?;
    f.gateway.set_bound(true);
    let (b, testing) = browser()?;
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    signed_in_by_hand(&reopened, 1, &b.profile, &b.cookies).await?;
    f.gateway.set_session(kept(false)?)?;
    redialled(&f, 2).await?;
    blank(&reopened, 2, &b.profile).await?;
    frames_counted(&f, 1, |frame| clean_reset(frame) && !kept_reset(frame)).await?;
    // Released once: a sign-in after it lasts through the next run's end.
    signed_in_by_hand(&reopened, 2, &b.profile, &b.cookies).await?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    // No run came before the redial, so this is the first kept reset.
    frames_counted(&f, 1, kept_reset).await?;
    assert!(
        b.cookies.is_file(),
        "the run after the release kept the sign-in"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-085
/// The switch turned off while the link was down, during a run that began before the drop: that run's end empties the
/// profile, once, as when `screen.keep_sign_in` comes during a run; the next run's end keeps.
#[tokio::test]
async fn rt_i_085_turned_off_while_the_link_was_down_during_a_run_empties_at_that_runs_end()
-> TestResult {
    let waits = Script::new(vec![Scripted::ToolCall {
        name: "shell".into(),
        arguments_json: json!({ "command": "sleep 2" }).to_string(),
        split_into: 1,
    }]);
    let f = Fixture::new(vec![waits, answer(), answer()]).await?;
    f.gateway.set_session(kept(true)?)?;
    f.gateway.set_bound(true);
    let (b, testing) = browser()?;
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    signed_in_by_hand(&reopened, 1, &b.profile, &b.cookies).await?;
    f.gateway.send(user()).await?;
    frames_counted(&f, 1, |frame| is_event(frame, "run.started")).await?;
    f.gateway.set_session(kept(false)?)?;
    redialled(&f, 2).await?;
    assert!(
        b.cookies.is_file(),
        "nothing is emptied while the run goes on"
    );
    f.wait_event("run.completed").await?;
    blank(&reopened, 2, &b.profile).await?;
    frames_counted(&f, 1, |frame| clean_reset(frame) && !kept_reset(frame)).await?;
    signed_in_by_hand(&reopened, 2, &b.profile, &b.cookies).await?;
    f.gateway.send(user()).await?;
    frames_counted(&f, 2, |frame| is_event(frame, "run.completed")).await?;
    frames_counted(&f, 2, kept_reset).await?;
    assert!(
        b.cookies.is_file(),
        "released once: the run after it kept the sign-in"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-085
/// The guard: the switch off before the drop and after it, and the person signing in during a Take over when the link
/// comes back. The redial changes nothing, so nothing is emptied: a redial never takes a sign-in the person is making.
#[tokio::test]
async fn rt_i_085_a_redial_with_the_switch_off_before_and_after_leaves_a_take_over_alone()
-> TestResult {
    let f = Fixture::new(vec![answer()]).await?;
    f.gateway.set_session(kept(false)?)?;
    f.gateway.set_bound(true);
    let (b, testing) = browser()?;
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    // The session's start emptied the profile once (a clean reset); the person then signs in by hand.
    signed_in_by_hand(&reopened, 1, &b.profile, &b.cookies).await?;
    frames_counted(&f, 1, |frame| clean_reset(frame) && !kept_reset(frame)).await?;
    redialled(&f, 2).await?;
    // A run after the redial, so the registration was surely handled: its end keeps, as every run's end does.
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    frames_counted(&f, 1, kept_reset).await?;
    assert!(
        b.cookies.is_file(),
        "the sign-in made during the Take over is still there"
    );
    assert_eq!(
        reopened.load(Ordering::SeqCst),
        2,
        "the browser only checked at the run's end, never emptied"
    );
    assert_eq!(
        f.gateway
            .frames()
            .iter()
            .filter(|frame| clean_reset(frame) && !kept_reset(frame))
            .count(),
        1,
        "no clean reset beyond the session's start"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}
