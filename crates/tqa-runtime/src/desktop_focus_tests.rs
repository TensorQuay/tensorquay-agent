//! RT-I-121: the desktop's browser window that is there while no window has the focus is given it, after a reset and
//! beside a run that starts the browser itself, against a scripted display.
use super::{FOCUS_POLL, begun, focused, tests::Idle};
use async_trait::async_trait;
use std::{sync::Arc, time::Duration};
use tqa_tools::builtin::computer::{
    driver::DriverError,
    x11::{Runner, XDo},
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A display whose browser window (7, process 4000) is there while no window has the focus, until something gives it
/// the focus; with `other`, another process's window (9) has it.
struct NobodysFocus {
    other: bool,
    given: std::sync::Mutex<Vec<String>>,
}

impl NobodysFocus {
    fn display(other: bool) -> Arc<Self> {
        Arc::new(Self {
            other,
            given: std::sync::Mutex::new(Vec::new()),
        })
    }

    fn given(&self) -> Vec<String> {
        self.given
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait]
impl Runner for NobodysFocus {
    async fn run(&self, _program: &str, args: &[String]) -> Result<String, DriverError> {
        let refused = || DriverError::Unavailable("the display refused the request".into());
        let mut given = self
            .given
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["getactivewindow" | "getwindowfocus"] if self.other => Ok("9\n".into()),
            ["getactivewindow" | "getwindowfocus"] if given.is_empty() => Err(refused()),
            ["getactivewindow" | "getwindowfocus"]
            | ["search", .., "--pid", "4000", "--name", _] => Ok("7\n".into()),
            ["getdisplaygeometry"] => Ok("1280 800\n".into()),
            ["getwindowpid", "7"] => Ok("4000\n".into()),
            ["getwindowpid", "9"] => Ok("1\n".into()),
            ["getwindowname", _] => Ok("about:blank - Chromium\n".into()),
            ["windowactivate", window] => {
                given.push((*window).to_owned());
                Ok(String::new())
            }
            _ => Err(refused()),
        }
    }
}

// TEST: RT-I-121
/// A browser window that is there while nothing has the focus is given it (26 Dec 2026: a window mapped before the
/// window manager started was taken over without the focus; the wait looked on for its whole bound, and the run's keys
/// went to no window). A window of another process that has the focus keeps it.
#[tokio::test]
async fn rt_i_121_a_browser_window_nobody_focused_is_given_the_focus() {
    let bound = Duration::from_millis(500);
    for (other, ready, activated) in [(false, true, vec!["7".to_owned()]), (true, false, vec![])] {
        let display = NobodysFocus::display(other);
        let x = XDo::new(display.clone());
        assert_eq!(
            focused(&x, 4_000, bound, Duration::from_millis(10)).await,
            ready,
            "another window in front: {other}"
        );
        assert_eq!(
            display.given(),
            activated,
            "another window in front: {other}"
        );
    }
}

// TEST: RT-I-121
/// A browser a run itself starts gets the same look, beside the run: `begun` answers at once (it isn't even async), and
/// the browser's window has the focus soon after. Another process's window keeps it, and with no browser started
/// nothing is looked at.
#[tokio::test]
async fn rt_i_121_a_browser_a_run_starts_is_given_the_focus_beside_the_run() -> TestResult {
    let display = NobodysFocus::display(false);
    begun(
        (Arc::new(Idle), Some((4_000, ()))),
        XDo::new(display.clone()),
    );
    assert!(display.given().is_empty(), "the run waited for the look");
    tokio::time::timeout(Duration::from_secs(5), async {
        while display.given().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "nobody gave the browser's window the focus")?;
    for (other, started) in [(true, Some((4_000, ()))), (false, None)] {
        let display = NobodysFocus::display(other);
        begun((Arc::new(Idle), started), XDo::new(display.clone()));
        tokio::time::sleep(FOCUS_POLL * 3).await;
        assert!(
            display.given().is_empty(),
            "another window in front: {other}"
        );
    }
    Ok(())
}
