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
