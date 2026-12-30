//! The day a run starts on, where its person is (PROMPT-U-033, RT-I-090), and the minute a saved screen is named by.
use crate::{RuntimeError, WallClock};
use std::{io::Read as _, path::Path, process::Command, sync::Arc};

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

/// The minute a saved screen is named by (RT-I-106): the person's, or UTC's where their zone can't be read, as the
/// prompt's day.
pub(crate) struct Minutes {
    wall: Arc<dyn WallClock>,
    zone: Option<String>,
}

impl Minutes {
    pub(crate) fn new(wall: Arc<dyn WallClock>, zone: Option<String>) -> Self {
        Self { wall, zone }
    }
}

impl tqa_tools::builtin::computer::LocalClock for Minutes {
    fn minute(&self) -> Option<String> {
        let now = time::OffsetDateTime::parse(
            &self.wall.timestamp().ok()?,
            &time::format_description::well_known::Rfc3339,
        )
        .ok()?;
        self.zone
            .as_deref()
            .and_then(|zone| written(now.unix_timestamp(), zone, "+%Y-%m-%d-%H%M"))
            .or_else(|| {
                let now = now.to_offset(time::UtcOffset::UTC);
                Some(format!(
                    "{:04}-{:02}-{:02}-{:02}{:02}",
                    now.year(),
                    u8::from(now.month()),
                    now.day(),
                    now.hour(),
                    now.minute()
                ))
            })
    }
}

/// The date `seconds` after 1970 in `zone`; none when the image has no such zone.
fn local(seconds: i64, zone: &str) -> Option<time::Date> {
    let text = written(seconds, zone, "+%Y-%m-%d")?;
    let mut parts = text.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    time::Date::from_calendar_date(year, time::Month::try_from(month).ok()?, day).ok()
}

/// The time `seconds` after 1970 in `zone`, as `date` writes it in `format`; none when the image has no such zone.
/// `date` itself would take an unknown zone for UTC and not say so.
fn written(seconds: i64, zone: &str, format: &str) -> Option<String> {
    if !tqa_types::valid_time_zone(zone) || !readable(&Path::new(ZONES).join(zone)) {
        return None;
    }
    let output = Command::new("date")
        .arg("-d")
        .arg(format!("@{seconds}"))
        .arg(format)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("TZ", zone)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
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

#[cfg(test)]
mod tests {
    use super::Minutes;
    use crate::{RuntimeError, WallClock};
    use std::sync::Arc;

    use tqa_tools::builtin::computer::LocalClock as _;

    struct Wall(Option<&'static str>);

    impl WallClock for Wall {
        fn timestamp(&self) -> Result<String, RuntimeError> {
            self.0
                .map(str::to_owned)
                .ok_or_else(|| RuntimeError::io("wall clock format"))
        }
    }

    fn minute(now: Option<&'static str>, zone: Option<&str>) -> Option<String> {
        Minutes::new(Arc::new(Wall(now)), zone.map(str::to_owned)).minute()
    }

    // TEST: RT-I-106
    #[test]
    fn rt_i_106_a_saved_screen_is_named_by_the_persons_minute() {
        let evening = Some("2026-12-25T23:04:59Z");
        // Already the next morning where the person is.
        assert_eq!(
            minute(evening, Some("Asia/Singapore")).as_deref(),
            Some("2026-12-26-0704")
        );
        for unread in [
            None,
            Some(""),
            Some("Atlantis/Capital"),
            Some("../etc/passwd"),
        ] {
            assert_eq!(
                minute(evening, unread).as_deref(),
                Some("2026-12-25-2304"),
                "{unread:?}: UTC, as the prompt's day"
            );
        }
        assert_eq!(minute(None, Some("Asia/Singapore")), None);
    }
}
