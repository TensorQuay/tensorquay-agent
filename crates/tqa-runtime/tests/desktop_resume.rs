//! RT-I-070's edges (ADR-0039 section 6, amended 10 Dec 2026; the review of 10 Dec 2026): a session that starts by
//! resuming an interrupted run empties the browser before the run goes on, so that run's end keeps what it left; and
//! an emptying that fails stays due, so the next run's end tries again.
#[path = "support/fixture.rs"]
mod support;
use serde_json::json;
use std::sync::atomic::Ordering;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_runtime::Runtime;
use tqa_testkit::{Script, Scripted};
use tqa_types::{ClientFrame, Event, ServerFrame};

fn desktop_session(keep: bool) -> Result<ClientFrame, Box<dyn std::error::Error>> {
    let mut value = serde_json::to_value(session()?)?;
    value["environment"] = json!({
        "template": "desktop", "digest": format!("sha256:{}", "a".repeat(64)),
        "capabilities": ["shell", "python", "node", "build", "browser", "desktop"],
    });
    if keep {
        value["keep_sign_in"] = json!(true);
    }
    Ok(ClientFrame::parse(&serde_json::to_vec(&value)?)?)
}

/// A history that ends inside a run: its message and its start, nothing after.
async fn interrupted() -> Result<Vec<ServerFrame>, Box<dyn std::error::Error>> {
    let f = Fixture::new(vec![answer()]).await?;
    let runtime = Runtime::new(f.deps()?)?;
    let shutdown = CancellationToken::new();
    let cancel = shutdown.clone();
    let task = tokio::spawn(async move { runtime.run(cancel).await });
    f.gateway.set_bound(true);
    f.gateway.wait_for_registrations(1).await?;
    f.gateway.send(user()).await?;
    let result = f.wait_event("run.completed").await;
    stop(shutdown, task).await?;
    result?;
    let stored = f.gateway.stored();
    f.gateway.shutdown().await?;
    let (mut user, mut started) = (false, false);
    Ok(stored
        .into_iter()
        .take_while(|frame| {
            let before = user && started;
            if let ServerFrame::Event { event, .. } = frame {
                user |= matches!(event, Event::MessageUser { .. });
                started |= matches!(event, Event::RunStarted { .. });
            }
            !before
        })
        .collect())
}

fn reset(frame: &ServerFrame, ok: bool, kept: bool) -> bool {
    matches!(frame, ServerFrame::ScreenReset { ok: o, kept: k, .. } if *o == ok && *k == kept)
}

async fn resets(f: &Fixture, count: usize, ok: bool, kept: bool) -> TestResult {
    wait_for(|| {
        f.gateway
            .frames()
            .iter()
            .filter(|frame| reset(frame, ok, kept))
            .count()
            == count
    })
    .await
}

// TEST: RT-I-070
/// A runtime that starts by resuming an interrupted run: the profile an earlier runtime left signed in is emptied
/// before the run goes on, and the run's end keeps what the run left in it, said with `kept`. Before, the session's
/// start was spent on this run's end, which emptied the browser the agent had just left for the person.
#[tokio::test]
async fn rt_i_070_a_resumed_runs_end_keeps_the_browser_it_left() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let stale = profile.join("Default").join("Cookies");
    std::fs::create_dir_all(stale.parent().ok_or("parent")?)?;
    std::fs::write(&stale, b"session=from-the-runtime-before")?;
    let left = profile.join("left-by-the-run");
    let history = interrupted().await?;
    let f = Fixture::with_history(
        vec![
            Script::new(vec![Scripted::ToolCall {
                name: "shell".into(),
                arguments_json: json!({
                    "command": format!("mkdir -p '{}' && echo page > '{}'", profile.display(), left.display()),
                })
                .to_string(),
                split_into: 1,
            }]),
            answer(),
        ],
        history,
    )
    .await?;
    f.gateway.set_session(desktop_session(false)?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let reopened = testing.browser_reopened.clone();
    let (shutdown, task) = f.launch_with(testing)?;
    f.wait_event("run.completed").await?;
    resets(&f, 1, true, true).await?;
    assert!(
        f.gateway.stored().iter().any(|frame| matches!(
            frame,
            ServerFrame::Event {
                event: Event::RunResumed { .. },
                ..
            }
        )),
        "the run was a resumed one"
    );
    assert!(
        !stale.exists(),
        "the sign-in of the runtime before was emptied at this session's start"
    );
    assert!(left.is_file(), "what the resumed run left is still there");
    assert_eq!(
        f.gateway
            .frames()
            .iter()
            .filter(|frame| matches!(frame, ServerFrame::ScreenReset { kept: false, .. }))
            .count(),
        0,
        "no end of this session emptied the browser"
    );
    assert_eq!(
        reopened.load(Ordering::SeqCst),
        1,
        "the browser was checked once, at the run's end"
    );
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}

// TEST: RT-I-070
/// An emptying that fails stays due. The switch is turned off between runs while the profile can't be removed: the
/// reset says it failed, the next run's end tries again and empties it, and the run after keeps as usual. Before,
/// nothing tried again, so the sign-ins the person had asked to end stayed.
#[tokio::test]
async fn rt_i_070_a_failed_emptying_is_tried_again_at_the_next_runs_end() -> TestResult {
    let browser = tempfile::tempdir()?;
    let profile = browser.path().join("profile");
    let cookies = profile.join("Default").join("Cookies");
    let f = Fixture::new(vec![answer(), answer()]).await?;
    f.gateway.set_session(desktop_session(true)?)?;
    f.gateway.set_bound(true);
    let testing = tqa_runtime::testing::TestingHooks::default();
    *testing.browser_profile.lock().map_err(|_| "lock")? = Some(profile.clone());
    let (shutdown, task) = f.launch_with(testing)?;
    f.gateway.wait_for_registrations(1).await?;
    // The session's start kept the profile (the switch is on).
    resets(&f, 1, true, true).await?;
    // A removal that fails for any user: the profile's path holds a file, so removing it as a directory is ENOTDIR.
    // A read-only directory wouldn't do: the Docker lane runs the tests as its user namespace's root, which writes
    // through any mode (GW-I-222's unit test says the same).
    std::fs::remove_dir_all(&profile)?;
    std::fs::write(&profile, b"not a directory")?;
    f.gateway
        .send(ClientFrame::ScreenKeepSignIn { on: false })
        .await?;
    resets(&f, 1, false, false).await?;
    assert!(
        profile.is_file(),
        "the emptying failed: nothing was removed"
    );
    // The profile is a directory again, with a sign-in in it: the next run's end tries again and empties it.
    std::fs::remove_file(&profile)?;
    std::fs::create_dir_all(cookies.parent().ok_or("parent")?)?;
    std::fs::write(&cookies, b"session=signed-in")?;
    f.gateway.send(user()).await?;
    f.wait_event("run.completed").await?;
    resets(&f, 1, true, false).await?;
    assert!(!cookies.exists(), "the next run's end emptied the profile");
    // And the run after keeps, as every run's end does.
    f.gateway.send(user()).await?;
    resets(&f, 2, true, true).await?;
    stop(shutdown, task).await?;
    f.gateway.shutdown().await?;
    Ok(())
}
