//! The name of a time zone as a browser gives it (IANA: `Asia/Singapore`, `America/Argentina/Buenos_Aires`, `UTC`).

/// The most bytes a zone's name may have.
pub const MAX_TIME_ZONE_BYTES: usize = 64;

/// Whether `name` has the shape of a zone's name: one to three parts between slashes, each of ASCII letters, digits,
/// `_`, `+` and `-`, the first beginning with a letter. So it can be neither a path out of the zone folder nor the
/// `:file` form of `TZ`. It says nothing about whether such a zone exists.
#[must_use]
pub fn valid_time_zone(name: &str) -> bool {
    name.len() <= MAX_TIME_ZONE_BYTES
        && name.starts_with(|first: char| first.is_ascii_alphabetic())
        && name.split('/').count() <= 3
        && name.split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_+-".contains(&byte))
        })
}

/// The zones Chrome (159) still gives by a name the zone database has replaced, with the name that replaced it. Debian
/// keeps the old names in a package of their own, which the sandbox images don't have, so there each would be UTC.
const RENAMED: [(&str, &str); 18] = [
    ("Africa/Asmera", "Africa/Asmara"),
    ("America/Buenos_Aires", "America/Argentina/Buenos_Aires"),
    ("America/Catamarca", "America/Argentina/Catamarca"),
    ("America/Cordoba", "America/Argentina/Cordoba"),
    ("America/Godthab", "America/Nuuk"),
    ("America/Indianapolis", "America/Indiana/Indianapolis"),
    ("America/Jujuy", "America/Argentina/Jujuy"),
    ("America/Louisville", "America/Kentucky/Louisville"),
    ("America/Mendoza", "America/Argentina/Mendoza"),
    ("Asia/Calcutta", "Asia/Kolkata"),
    ("Asia/Katmandu", "Asia/Kathmandu"),
    ("Asia/Rangoon", "Asia/Yangon"),
    ("Asia/Saigon", "Asia/Ho_Chi_Minh"),
    ("Atlantic/Faeroe", "Atlantic/Faroe"),
    ("Europe/Kiev", "Europe/Kyiv"),
    ("Pacific/Enderbury", "Pacific/Kanton"),
    ("Pacific/Ponape", "Pacific/Pohnpei"),
    ("Pacific/Truk", "Pacific/Chuuk"),
];

/// The name the zone database has now for `name`, when a browser gives an old one; any other name as it is.
#[must_use]
pub fn current_time_zone(name: &str) -> &str {
    RENAMED
        .iter()
        .find(|(old, _)| *old == name)
        .map_or(name, |(_, new)| new)
}

#[cfg(test)]
mod tests {
    use super::{RENAMED, current_time_zone, valid_time_zone};

    // TEST: GW-I-570
    #[test]
    fn a_zones_old_name_becomes_the_current_one() {
        assert_eq!(current_time_zone("Asia/Calcutta"), "Asia/Kolkata");
        assert_eq!(current_time_zone("Asia/Singapore"), "Asia/Singapore");
        for (old, new) in RENAMED {
            assert!(valid_time_zone(old) && valid_time_zone(new), "{old}");
            assert_eq!(current_time_zone(new), new, "{old}");
        }
    }

    // TEST: GW-I-570
    #[test]
    fn a_zones_name_is_never_a_path_or_a_file() {
        for name in [
            "UTC",
            "Asia/Singapore",
            "America/Argentina/Buenos_Aires",
            "Etc/GMT+8",
            "America/Port-au-Prince",
        ] {
            assert!(valid_time_zone(name), "{name}");
        }
        let long = "A".repeat(65);
        for name in [
            "",
            "/etc/localtime",
            "../etc/passwd",
            "Asia/../passwd",
            "Asia//Singapore",
            "Asia/",
            ":Asia/Singapore",
            "Asia/Singapore\n",
            "Asia/Singapore=x",
            "A/b/c/d",
            "+8",
            "Zürich",
            long.as_str(),
        ] {
            assert!(!valid_time_zone(name), "{name:?}");
        }
        assert!(valid_time_zone(&long[1..]));
    }
}
