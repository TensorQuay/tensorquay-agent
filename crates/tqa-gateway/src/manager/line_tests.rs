//! GW-U-264: the line of the runs that wait for a place keeps each one's first moment in it.
use super::Line;
use time::macros::datetime;
use uuid::Uuid;

// TEST: GW-U-264
#[test]
fn gw_u_264_a_run_keeps_its_moment_in_the_line_until_it_leaves() {
    let (line, run) = (Line::default(), Uuid::now_v7());
    let (early, late) = (
        datetime!(2026-12-16 10:00:00 UTC),
        datetime!(2026-12-16 11:00:00 UTC),
    );
    assert_eq!(line.leave(run), None, "it never waited");
    line.enter(run, early);
    line.enter(run, late);
    assert!(line.holds(run));
    assert_eq!(line.columns(), (vec![run], vec![early]), "not moved back");
    // Its worker runs, finds no place again (no free subnet, say) and takes its old place in the line.
    let since = line.leave(run);
    assert_eq!(since, Some(early));
    assert!(!line.holds(run));
    line.enter(run, since.unwrap_or(late));
    assert_eq!(line.columns(), (vec![run], vec![early]));
}
