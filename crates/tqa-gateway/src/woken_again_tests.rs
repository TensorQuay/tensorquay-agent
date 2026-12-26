//! GW-U-321: how often a task whose every run fails is woken.
use super::over;

/// When the wakes go, in seconds after the first failure, with a look every `every` seconds until `until`.
fn wakes(every: u32, until: u32) -> Vec<u32> {
    let mut failed = vec![0];
    for now in (every..=until).step_by(every as usize) {
        let last = failed.last().copied().unwrap_or(0);
        if over(failed.len(), f64::from(now - last)) {
            failed.push(now);
        }
    }
    failed.split_off(1)
}

// TEST: GW-U-321
#[test]
fn gw_u_321_the_pause_grows_to_fifteen_minutes_and_stays_there() {
    assert_eq!(
        wakes(15, 600),
        [15, 75, 375],
        "a team, ten minutes: 40 before"
    );
    assert_eq!(
        wakes(5, 600),
        [5, 65, 365],
        "a channel, ten minutes: 120 before"
    );
    assert_eq!(
        wakes(15, 2 * 3600).len(),
        10,
        "a team's two hours: 480 before"
    );
    assert_eq!(
        wakes(5, 24 * 3600).len(),
        98,
        "a channel's day: 17,280 before"
    );
    assert!(over(0, 0.0), "nothing failed: no pause");
    assert!(
        !over(1000, 899.0) && over(1000, 900.0),
        "never longer than fifteen minutes"
    );
}
