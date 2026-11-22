use super::network_age;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};

// TEST: GW-U-244
#[test]
fn gw_u_242_an_orphaned_network_is_as_old_as_the_engine_says() -> Result<(), time::error::Parse> {
    let now = OffsetDateTime::parse("2026-11-22T00:05:00Z", &Rfc3339)?;
    // The engine's own form: nanoseconds and the host's offset (07:00 at +08:00 is 23:00 the day before, in UTC).
    assert_eq!(
        network_age(Some("2026-11-21T23:00:00.123456789Z"), now),
        3_899
    );
    assert_eq!(
        network_age(Some("2026-11-22T07:00:00.123456789+08:00"), now),
        3_899
    );
    assert_eq!(network_age(Some("2026-11-22T00:04:00Z"), now), 60);
    Ok(())
}

// TEST: GW-U-244
#[test]
fn gw_u_242_a_network_without_a_readable_time_reads_0_s() -> Result<(), time::error::Parse> {
    let now = OffsetDateTime::parse("2026-11-22T00:05:00Z", &Rfc3339)?;
    assert_eq!(network_age(None, now), 0);
    assert_eq!(network_age(Some(""), now), 0);
    assert_eq!(network_age(Some("yesterday"), now), 0);
    assert_eq!(
        network_age(
            Some("0001-01-01T00:00:00Z"),
            now - Duration::days(1_000_000)
        ),
        0
    );
    // A time after now (another host's clock): never a negative or huge age.
    assert_eq!(network_age(Some("2026-11-22T00:06:00Z"), now), 0);
    Ok(())
}
