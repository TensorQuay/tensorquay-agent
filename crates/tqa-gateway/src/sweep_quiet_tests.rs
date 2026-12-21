//! GW-U-283: a sweep that fails because the database can't be reached says so once when the failures begin, then at
//! most once every 10 minutes, and once when it works again (the database-stops design, D8).
use super::{Quiet, SAY_EVERY, Said};
use crate::GatewayError;
use std::time::Duration;
use tokio::time::Instant;

// TEST: GW-U-283
#[test]
fn gw_u_283_a_sweep_without_its_database_says_so_once_then_every_ten_minutes() {
    assert_eq!(SAY_EVERY, Duration::from_mins(10));
    let mut quiet = Quiet::new("channel decision sweep");
    let start = Instant::now();
    let gone: Result<(), GatewayError> = Err(GatewayError::StoreUnavailable);
    assert_eq!(
        quiet.note(&Ok::<(), GatewayError>(()), start),
        Said::Nothing
    );
    assert_eq!(quiet.note(&gone, start), Said::Began);
    // Every 5 s for almost ten minutes: nothing more.
    for tick in 1..120 {
        assert_eq!(
            quiet.note(&gone, start + Duration::from_secs(5 * tick)),
            Said::Nothing
        );
    }
    assert_eq!(
        quiet.note(&gone, start + SAY_EVERY),
        Said::Still { failures: 121 }
    );
    assert_eq!(
        quiet.note(&gone, start + SAY_EVERY + Duration::from_secs(5)),
        Said::Nothing
    );
    let back = start + SAY_EVERY + Duration::from_secs(10);
    assert_eq!(
        quiet.note(&Ok::<(), GatewayError>(()), back),
        Said::Back { failures: 122 }
    );
    assert_eq!(quiet.note(&Ok::<(), GatewayError>(()), back), Said::Nothing);
    // Gone again: a new beginning.
    assert_eq!(
        quiet.note(&gone, back + Duration::from_secs(5)),
        Said::Began
    );
    // Any other failure is said each time, as before, and isn't the database's.
    let mut other = Quiet::new("channel uploads sweep");
    let failed: Result<(), GatewayError> = Err(GatewayError::FilesUnavailable);
    assert_eq!(
        other.note(&failed, start),
        Said::Failed("files_unavailable")
    );
    assert_eq!(
        other.note(&failed, start),
        Said::Failed("files_unavailable")
    );
    assert_eq!(
        other.note(&Ok::<(), GatewayError>(()), start),
        Said::Nothing
    );
}
