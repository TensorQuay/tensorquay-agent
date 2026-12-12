//! The browser's launch (TOOL-U-165), apart from `tests.rs`, which holds the driver's protocol tests.
use super::Browser;
use crate::builtin::computer::driver::DriverError;

type TestResult = Result<(), Box<dyn std::error::Error>>;

// TEST: TOOL-U-165
/// A browser that exits before writing its port file fails the launch at once, saying so: Chromium exits so when a
/// browser already runs on the profile, which it hands the launch to. The launch waited out its 15 s bound for a port
/// file that never came, at every run's start and end of the Product Owner's Desktop task (12 Dec 2026).
#[tokio::test]
async fn tool_u_165_a_browser_that_exits_before_its_port_file_fails_the_launch_at_once()
-> TestResult {
    let dir = tempfile::tempdir()?;
    let profile = dir.path().join("profile");
    std::fs::create_dir(&profile)?;
    let binary = dir.path().join("browser");
    std::fs::write(&binary, "#!/bin/sh\nsleep 0.2\nexit 0\n")?;
    std::fs::set_permissions(
        &binary,
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )?;
    let started = std::time::Instant::now();
    let Err(DriverError::Unavailable(reason)) = Browser::launch(&binary, &profile).await else {
        return Err("the launch of a browser that exited succeeded".into());
    };
    let took = started.elapsed();
    assert!(
        took < std::time::Duration::from_secs(5),
        "failed after {took:?}, not at once"
    );
    assert!(
        reason.contains("exited before opening its debugging port"),
        "{reason}"
    );
    Ok(())
}
