//! The day a run starts on, where its person is (PROMPT-U-033, RT-I-090).
use crate::{RuntimeError, WallClock};
use std::{io::Read as _, path::Path, process::Command};

/// Where the image keeps its time zones.
const ZONES: &str = "/usr/share/zoneinfo";

/// A calendar date and the zone it is that date in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LocalDay {
    pub date: time::Date,
    pub zone: String,
}

/// The date now in `zone`, or in UTC, saying so, when there is no zone or the image can't read it. The image's own
/// `date` works it out, so the prompt always agrees with the `date` a command runs.
///
/// # Errors
/// The wall clock's.
pub(crate) fn today(wall: &dyn WallClock, zone: Option<&str>) -> Result<LocalDay, RuntimeError> {
    let now = time::OffsetDateTime::parse(
        &wall.timestamp()?,
        &time::format_description::well_known::Rfc3339,
    )
    .map_err(|_| RuntimeError::io("wall clock format"))?;
    if let Some(zone) = zone {
        if let Some(date) = local(now.unix_timestamp(), zone) {
            return Ok(LocalDay {
                date,
                zone: zone.to_owned(),
            });
        }
        tracing::warn!("the sandbox's time zone can't be read; this run's date is in UTC");
    }
    Ok(LocalDay {
        date: now.date(),
        zone: "UTC".into(),
    })
}

/// The date `seconds` after 1970 in `zone`; none when the image has no such zone. `date` itself would take an unknown
/// zone for UTC and not say so.
fn local(seconds: i64, zone: &str) -> Option<time::Date> {
    if !tqa_types::valid_time_zone(zone) || !readable(&Path::new(ZONES).join(zone)) {
        return None;
    }
    let output = Command::new("date")
        .arg("-d")
        .arg(format!("@{seconds}"))
        .arg("+%Y-%m-%d")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("TZ", zone)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8(output.stdout).ok()?;
    let mut parts = text.trim().splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    time::Date::from_calendar_date(year, time::Month::try_from(month).ok()?, day).ok()
}

/// Whether `path` is a zone's file: a regular one that begins as every such file does.
fn readable(path: &Path) -> bool {
    let mut magic = [0; 4];
    path.is_file()
        && std::fs::File::open(path)
            .and_then(|mut file| file.read_exact(&mut magic))
            .is_ok()
        && &magic == b"TZif"
}
