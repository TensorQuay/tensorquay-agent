//! GW-U-328: what is kept of a task's failed start, and for whom.
use super::{Ended, StartFailures};
use tqa_types::{ErrorCode, StartCause};
use uuid::Uuid;

fn ended(cause: Option<StartCause>) -> Ended {
    Ended {
        code: ErrorCode::SandboxFailed,
        cause,
    }
}

// TEST: GW-U-328
#[test]
fn gw_u_328_the_next_start_counts_a_failure_once_and_unsent_messages_keep_its_cause() {
    let (task, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let kept = StartFailures::default();
    assert!(!kept.begin(task), "nothing failed");

    let memory = ended(Some(StartCause::Memory));
    kept.keep(task, memory);
    assert_eq!(kept.last(task), Some(memory));
    assert!(kept.begin(task), "the start after it");
    assert!(!kept.begin(task), "and only that one");
    assert_eq!(kept.last(task), None, "a start has begun since");
    assert_eq!(kept.cause(task), Some(StartCause::Memory));
    assert_eq!(kept.cause(other), None);

    let history = ended(Some(StartCause::History));
    kept.keep(task, history);
    assert_eq!(kept.last(task), Some(history), "a newer failure");
    assert_eq!(kept.cause(task), Some(StartCause::History));
    assert!(kept.begin(task), "counts again");

    kept.unknown(task);
    assert_eq!(kept.cause(task), None, "a newer one of another kind");
    assert!(!kept.begin(task), "and doesn't count");

    kept.keep(task, memory);
    kept.forget(task);
    assert_eq!((kept.last(task), kept.cause(task)), (None, None));
    assert!(!kept.begin(task), "the task is over");
}
