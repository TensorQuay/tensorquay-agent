use super::{Admit, admit, exited, printed};
use std::time::Duration;
use tokio::time::Instant;
use tqa_types::WatcherExit;

// TEST: GW-U-246
/// The bound counts the last hour: past it one word of the limit, then nothing until the oldest wake is an hour old.
#[test]
fn gw_u_246_the_bound_counts_the_last_hour() -> Result<(), Box<dyn std::error::Error>> {
    let id: tqa_types::ConversationId = uuid::Uuid::now_v7().to_string().parse()?;
    let start = Instant::now();
    assert_eq!(admit(&id, 2, start), Admit::Wake);
    assert_eq!(admit(&id, 2, start + Duration::from_secs(10)), Admit::Wake);
    assert_eq!(admit(&id, 2, start + Duration::from_secs(20)), Admit::Limit);
    assert_eq!(admit(&id, 2, start + Duration::from_secs(30)), Admit::Drop);
    assert_eq!(
        admit(&id, 2, start + Duration::from_secs(3601)),
        Admit::Wake,
        "the first is an hour old"
    );
    assert_eq!(admit(&id, 0, start), Admit::Drop, "0 turns wakes off");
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
