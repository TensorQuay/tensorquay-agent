use super::{Admit, SandboxEnd, admit, exited, printed, sandbox_ended};
use std::time::Duration;
use tokio::time::Instant;
use tqa_types::WatcherExit;

// TEST: GW-U-246
/// The bound counts the last hour: past it one word of the limit, then nothing until the oldest wake is an hour old.
#[test]
fn gw_u_246_the_bound_counts_the_last_hour() -> Result<(), Box<dyn std::error::Error>> {
    let id: tqa_types::ConversationId = uuid::Uuid::now_v7().to_string().parse()?;
    let start = Instant::now();
    assert_eq!(admit(&id, 2, None, start), Admit::Wake);
    assert_eq!(
        admit(&id, 2, None, start + Duration::from_secs(10)),
        Admit::Wake
    );
    assert_eq!(
        admit(&id, 2, None, start + Duration::from_secs(20)),
        Admit::Limit
    );
    assert_eq!(
        admit(&id, 2, None, start + Duration::from_secs(30)),
        Admit::Drop
    );
    assert_eq!(
        admit(&id, 2, None, start + Duration::from_secs(3601)),
        Admit::Wake,
        "the first is an hour old"
    );
    assert_eq!(admit(&id, 0, None, start), Admit::Drop, "0 turns wakes off");
    Ok(())
}

// TEST: GW-U-352
/// A wake that comes twice, live and as one found without a turn after its sandbox linked again, counts once and is told the
/// same both times; the next one has its place.
#[test]
fn gw_u_352_a_wake_that_comes_twice_counts_once() -> Result<(), Box<dyn std::error::Error>> {
    let id: tqa_types::ConversationId = uuid::Uuid::now_v7().to_string().parse()?;
    let start = Instant::now();
    let at =
        |seq: u64, secs: u64| admit(&id, 2, Some(seq.into()), start + Duration::from_secs(secs));
    assert_eq!(at(1, 0), Admit::Wake);
    assert_eq!(at(1, 1), Admit::Wake, "again, not counted");
    assert_eq!(at(4, 2), Admit::Wake, "the second of two");
    assert_eq!(at(7, 3), Admit::Limit);
    assert_eq!(at(1, 4), Admit::Wake, "still what it was");
    assert_eq!(
        at(7, 5),
        Admit::Limit,
        "the word of the bound, once by its key"
    );
    assert_eq!(at(9, 6), Admit::Drop);
    assert_eq!(at(9, 3601), Admit::Wake, "a dropped one was never counted");
    Ok(())
}

// TEST: GW-U-247
/// The sentence bounds what it quotes as the runtime does, and counts what it left out.
#[test]
fn gw_u_247_the_sentence_bounds_its_lines() {
    let long = "é".repeat(600);
    let said = printed("w2", std::slice::from_ref(&long), 0);
    assert!(
        said.contains(&"é".repeat(512)) && !said.contains(&"é".repeat(513)),
        "a line is cut at 1 KiB"
    );
    let many: Vec<String> = (0..25).map(|n| format!("line {n}")).collect();
    let said = printed("w2", &many, 4);
    assert!(said.contains("line 19") && !said.contains("line 20"));
    assert!(said.contains("(9 more lines were left out.)"), "{said}");
    let said = exited(
        "w2",
        &WatcherExit {
            status: "signal: 9 (SIGKILL)".into(),
            last: Vec::new(),
        },
    );
    assert_eq!(said, "Your watcher w2 ended: signal: 9 (SIGKILL).");
}

// TEST: GW-U-251
/// An exit the shell gives for a command it couldn't find (127) or couldn't run (126) says so (ADR-0042; the
/// real-model check of 13 Dec 2026: `inotifywait` isn't installed, and the wake said only "exit status: 127"); any
/// other status is said as it is.
#[test]
fn gw_u_251_an_exit_says_when_the_command_wasn_t_found() {
    let ended = |status: &str| {
        exited(
            "w1",
            &WatcherExit {
                status: status.into(),
                last: Vec::new(),
            },
        )
    };
    assert_eq!(
        ended("exit status: 127"),
        "Your watcher w1 ended: exit status: 127 (a command it runs wasn't found: is it installed here?)."
    );
    assert_eq!(
        ended("exit status: 126"),
        "Your watcher w1 ended: exit status: 126 (a command it runs couldn't be run: is it executable?)."
    );
    assert_eq!(
        ended("exit status: 1"),
        "Your watcher w1 ended: exit status: 1."
    );
    assert_eq!(
        ended("exit status: 1270"),
        "Your watcher w1 ended: exit status: 1270."
    );
}

// TEST: GW-U-254
/// A sandbox that ended under running watchers (GW-I-428) is said as a watcher's end, the first watcher's, naming each
/// watcher with its command (a long one cut at 1 KiB), why the sandbox ended, and how to start them again.
#[test]
fn gw_u_254_a_sandbox_s_end_names_its_watchers_and_why() {
    let said = sandbox_ended(
        &[("w2", "tail -f chat.log"), ("w3", "watch-stock")],
        SandboxEnd::Lifetime,
    );
    assert_eq!(
        said,
        "Your watcher w2 ended: its sandbox reached the installation's lifetime limit for a sandbox, which stopped every \
         watcher in it (w2 ran `tail -f chat.log`; w3 ran `watch-stock`). None of them is running now: if you still \
         need one, start it again with tqa-watch."
    );
    assert!(
        sandbox_ended(&[("w1", "x")], SandboxEnd::Lost)
            .starts_with("Your watcher w1 ended: its sandbox stopped unexpectedly,")
    );
    assert!(
        sandbox_ended(&[("w1", "x")], SandboxEnd::Restart)
            .contains("was gone when the gateway started again")
    );
    // TEST: GW-U-362
    for (end, why) in [
        (SandboxEnd::Administrator, "was stopped by an administrator"),
        (
            SandboxEnd::Environment,
            "ended as the task's environment was changed",
        ),
        (
            SandboxEnd::Quota,
            "was ended as its workspace is over its quota",
        ),
    ] {
        let said = sandbox_ended(&[("w1", "x")], end);
        assert!(
            said.starts_with(&format!(
                "Your watcher w1 ended: its sandbox {why}, which stopped every watcher in it"
            )),
            "{said}"
        );
    }
    let long = "é".repeat(600);
    let said = sandbox_ended(&[("w1", &long)], SandboxEnd::Lost);
    assert!(
        said.contains(&"é".repeat(512)) && !said.contains(&"é".repeat(513)),
        "a command is cut at 1 KiB"
    );
}
