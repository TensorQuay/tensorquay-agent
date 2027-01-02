//! CORE-E-070: what makes the task's history file from the stored journal holds no more of it at once than the runtime's own
//! memory may (found by reading on 30 Dec 2026: it held the task's longest run whatever its size, before the first step).
mod stored_journal;
mod support;
use stored_journal::*;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_context::{HeldBound, from_summary};
use tqa_core::HistoryFiler;

const LATER: u64 = 1_000_000;
/// Two of the journal's runs, with their summary, stay under it.
const ENOUGH: HeldBound = HeldBound {
    frames: 1000,
    bytes: 100_000,
};
const TOO_LITTLE: [HeldBound; 2] = [
    HeldBound {
        frames: 1000,
        bytes: 10_000,
    },
    HeldBound {
        frames: 30,
        bytes: 100_000,
    },
];

// TEST: CORE-E-070
/// A run that is longer than the bound: the run goes on without the file, as after any failure, and nobody is sent to one. The
/// journal isn't read again for it. With room for its longest stretch, a journal many times as large is made.
#[tokio::test]
async fn core_e_070_the_file_is_made_within_a_bound() -> TestResult {
    let whole = journal(12, "request 1")?;
    let memory = from_summary(&whole).ok_or("it wasn't cut")?;
    assert!(
        serde_json::to_vec(&whole)?.len() > 2 * ENOUGH.bytes,
        "control: the whole is over the bound"
    );
    for (beside_from, bound) in [LATER, 100]
        .into_iter()
        .flat_map(|from| TOO_LITTLE.map(|bound| (from, bound)))
    {
        let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
        let filer =
            HistoryFiler::bounded(stored.clone(), beside_from, bound, CancellationToken::new());
        run(&memory, &filer, place.path()).await?;
        filer.settled().await;
        for number in 2..=3 {
            let given = run(&memory, &filer, place.path()).await?;
            filer.settled().await;
            assert!(!given.contains(HISTORY), "run {number}, {bound:?}: {given}");
        }
        assert_eq!(stored.begun(), 1, "read again and again: {bound:?}");
        assert!(!place.path().join(HISTORY).exists(), "{bound:?}");
    }
    let (stored, place) = (Stored::new(whole.clone(), OPEN), tempfile::tempdir()?);
    let filer = HistoryFiler::bounded(stored, LATER, ENOUGH, CancellationToken::new());
    let given = run(&memory, &filer, place.path()).await?;
    assert!(given.contains(SEARCH), "{given}");
    Ok(())
}
