use super::*;

#[test]
fn tool_u_006_cleanup_failure_preserves_primary_error() {
    for primary in [ToolError::Timeout, ToolError::Cancelled] {
        assert_eq!(
            outcome(Err(primary.clone()), Err(ToolError::Io("cleanup".into()))),
            Err(primary)
        );
    }
}

#[test]
fn tool_u_006_cleanup_failure_replaces_only_success() {
    assert_eq!(
        outcome(
            Ok(ToolOutput::text("ok")),
            Err(ToolError::Io("cleanup".into()))
        ),
        Err(ToolError::Io("cleanup".into()))
    );
    assert_eq!(
        outcome(Ok(ToolOutput::text("ok")), Ok(())),
        Ok(ToolOutput::text("ok"))
    );
}

// Linux only: macOS reports a zombie-only group as EPERM, which already reads as no members.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn tool_u_023_exited_member_left_to_this_process_is_not_background()
-> Result<(), Box<dyn std::error::Error>> {
    use nix::{
        sys::wait::{Id, WaitPidFlag, waitid},
        unistd::Pid,
    };
    use std::os::unix::process::CommandExt as _;
    let mut command = Command::new("sh");
    command
        .args(["-c", "read line || true"])
        .stdin(Stdio::piped());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command.process_group(0).kill_on_drop(true);
    let mut group = ProcessGroup::spawn(&mut command)?;
    let leader = i32::try_from(group.child.id().ok_or("leader id")?)?;
    // A direct child in the group stands in for a member reparented to this child subreaper.
    let mut member = std::process::Command::new("true")
        .process_group(leader)
        .spawn()?;
    let member_id = Pid::from_raw(i32::try_from(member.id())?);
    // Observe the exit without reaping it, so only this process can clear the zombie.
    let flags = WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT;
    tokio::task::spawn_blocking(move || waitid(Id::Pid(member_id), flags)).await??;
    drop(group.child.stdin.take());
    let limit = Limit::new(None, &ToolLimits::RECOMMENDED);
    let collected = Box::pin(collect(&mut group, 4096, std::future::pending(), &limit));
    // Real time bounds the wait because a real process is observed.
    let output = tokio::time::timeout(Duration::from_secs(3), collected).await??;
    assert_eq!((output.exit_code, output.text.as_str()), (Some(0), ""));
    let reaped = member.try_wait().map_err(|error| error.raw_os_error());
    assert_eq!(reaped.err(), Some(Some(nix::errno::Errno::ECHILD as i32)));
    Ok(())
}

#[test]
fn tool_u_006_a_command_runs_two_minutes_unless_it_asks_for_up_to_ten() {
    let limits = ToolLimits::RECOMMENDED;
    let of = |timeout_ms| {
        let limit = Limit::new(timeout_ms, &limits);
        (limit.timeout, limit.asked, limit.longest)
    };
    let (two, ten) = (Duration::from_mins(2), Duration::from_mins(10));
    assert_eq!(of(None), (two, false, ten));
    assert_eq!(of(Some(45_000)), (Duration::from_secs(45), true, ten));
    assert_eq!(of(Some(600_000)), (ten, true, ten));
    assert_eq!(of(Some(u64::MAX)), (ten, true, ten));
    // A context whose longest is below the default (a test's, `done`'s) runs to its longest.
    let mut low = ToolLimits::RECOMMENDED;
    low.shell_timeout = Duration::from_millis(150);
    assert_eq!(Limit::new(None, &low).timeout, Duration::from_millis(150));
}

#[test]
fn tool_u_006_the_description_tells_the_model_both_limits() {
    assert_eq!(
        Shell::new().spec().description,
        "Run a command inside the sandbox. It is stopped after 2 minutes unless timeout_ms asks for longer, up to \
         600000 (10 minutes): give a slow command, such as installing packages or a build, a longer timeout_ms."
    );
}

#[test]
fn tool_u_006_a_stopped_command_says_which_limit_it_reached_and_what_it_printed() {
    let limits = ToolLimits::RECOMMENDED;
    let notice = |timeout_ms, printed| stopped_notice(&Limit::new(timeout_ms, &limits), printed);
    assert_eq!(
        notice(None, "Collecting numpy\n"),
        "the command was stopped after 2 minutes, the limit when timeout_ms isn't set. A slow command, such as an \
         install or a build, can ask for up to 600000 (10 minutes) with timeout_ms. What it printed before it was \
         stopped:\nCollecting numpy\n"
    );
    assert_eq!(
        notice(Some(1500), ""),
        "the command was stopped after 1500 ms, the timeout_ms it asked for. A command can ask for up to 600000 \
         (10 minutes). It printed nothing."
    );
    assert_eq!(
        notice(Some(900_000), "step 9\n"),
        "the command was stopped after 10 minutes, the longest a command may run. Split the work into shorter \
         commands. What it printed before it was stopped:\nstep 9\n"
    );
    assert_eq!(
        [60_000, 45_000, 1000, 61_000].map(|ms| words(Duration::from_millis(ms))),
        ["1 minute", "45 seconds", "1 second", "61 seconds"]
    );
}

#[test]
fn tool_u_011_a_stopped_command_is_a_timeout_whose_output_reaches_only_the_model() {
    let secret = "fixture private command output";
    let error = ToolError::CommandTimeout(StoppedOutput::new(format!(
        "the command was stopped. {secret}"
    )));
    assert_eq!((error.code(), error.failure_code()), ("timeout", "timeout"));
    assert_eq!(error.to_string(), "tool deadline elapsed");
    assert!(!format!("{error:?}").contains(secret));
    // Whole, past the 500 characters other failures are cut to: the shell's output cap bounds it.
    let long = "x".repeat(4000);
    let error = ToolError::CommandTimeout(StoppedOutput::new(long.clone()));
    assert_eq!(error.model_message(), format!("timeout: {long}"));
}

// A real command: what it printed on both streams before its limit comes back with the notice, and it is stopped.
#[tokio::test]
async fn tool_u_006_a_command_past_its_limit_returns_what_it_printed()
-> Result<(), Box<dyn std::error::Error>> {
    let mut command = Command::new("sh");
    command.args(["-c", "printf 'one\\n'; printf 'two\\n' >&2; exec sleep 30"]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.process_group(0).kill_on_drop(true);
    let mut group = ProcessGroup::spawn(&mut command)?;
    let mut limits = ToolLimits::RECOMMENDED;
    limits.shell_default_timeout = Duration::from_millis(500);
    let limit = Limit::new(None, &limits);
    let started = std::time::Instant::now();
    let result = Box::pin(collect(
        &mut group,
        4096,
        tokio::time::sleep(limit.timeout),
        &limit,
    ))
    .await;
    assert!(started.elapsed() < Duration::from_secs(10));
    let Err(error @ ToolError::CommandTimeout(_)) = result else {
        return Err(format!("expected a command timeout, got {result:?}").into());
    };
    // The two streams are read as their lines arrive, and which pipe is read first is the scheduler's: on a busy
    // runner the error line came first (main's CI, 12 Dec 2026). Both lines, each whole, in either order.
    let message = error.model_message();
    let printed = message
        .strip_prefix(
            "timeout: the command was stopped after 500 ms, the limit when timeout_ms isn't set. A slow command, such \
             as an install or a build, can ask for up to 600000 (10 minutes) with timeout_ms. What it printed before \
             it was stopped:\n",
        )
        .ok_or_else(|| format!("the notice is missing: {message:?}"))?;
    assert!(
        printed == "one\n[stderr] two\n" || printed == "[stderr] two\none\n",
        "what it printed: {printed:?}"
    );
    Ok(())
}
