//! GW-U-325: how many of a watcher's waiting reports go as one turn, by themselves (ADR-0048 section 14).
use super::{NOTE, fitting, sentence};
use tqa_types::MAX_USER_MESSAGE_BYTES;

// TEST: GW-U-325
#[test]
fn gw_u_325_what_goes_fits_one_turn() {
    let turn = |sizes: &[usize]| fitting(sizes.iter().copied());
    assert_eq!(turn(&[]), 0);
    assert_eq!(turn(&[MAX_USER_MESSAGE_BYTES]), 1, "always the newest");
    let half = (MAX_USER_MESSAGE_BYTES - NOTE) / 2 - 2;
    assert_eq!(turn(&[half, half, 1]), 2);
    assert_eq!(turn(&[half, half + 1]), 1);
    assert!(sentence::older(u64::MAX).len() <= NOTE);
}

// TEST: GW-U-253
/// The web takes this sentence off a turn as it does the others (`origin-text.ts`): change both together.
#[test]
fn gw_u_253_the_sentence_of_what_is_left_out_is_pinned() {
    assert_eq!(
        sentence::older(12),
        "Older reports of your watchers that are left out here, as they came while this task's runs failed: 12.\n\n"
    );
}
