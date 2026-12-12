//! A response body as text: UTF-8 as always, or windows-1252 when the server named it (TOOL-U-164).
//!
//! The labels browsers read as windows-1252 are the WHATWG Encoding Standard's: Latin-1 and US-ASCII among them, so a
//! page served as `charset=iso-8859-1` reads as a browser shows it. A body that is valid UTF-8 is read as UTF-8 whatever
//! its label says, as it was before this decoding existed; any other body is refused, naming the charset it gave.
use crate::ToolError;
use std::borrow::Cow;

/// Every label the WHATWG Encoding Standard maps to windows-1252, lowercase.
const WINDOWS_1252_LABELS: [&str; 17] = [
    "ansi_x3.4-1968",
    "ascii",
    "cp1252",
    "cp819",
    "csisolatin1",
    "ibm819",
    "iso-8859-1",
    "iso-ir-100",
    "iso8859-1",
    "iso88591",
    "iso_8859-1",
    "iso_8859-1:1987",
    "l1",
    "latin1",
    "us-ascii",
    "windows-1252",
    "x-cp1252",
];

/// The 32 code points of bytes 0x80 to 0x9F in windows-1252; every other byte is its own code point. The five bytes the
/// encoding leaves unassigned keep their Latin-1 control code, as the standard's index does.
const HIGH_CONTROLS: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

/// The `charset` parameter of a `Content-Type` value, lowercase and unquoted, when it is a plausible label: up to 40
/// characters of ASCII letters, digits and `-_.:`. A value outside that is treated as not named, so nothing the server
/// sends beyond a label reaches the model's error text.
pub(super) fn label(content_type: &str) -> Option<String> {
    content_type.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("charset") {
            return None;
        }
        let value = value.trim().trim_matches('"').trim().to_ascii_lowercase();
        let plausible = !value.is_empty()
            && value.len() <= 40
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte));
        plausible.then_some(value)
    })
}

/// The body as text, by the rule in the module's comment.
pub(super) fn decode<'a>(bytes: &'a [u8], label: Option<&str>) -> Result<Cow<'a, str>, ToolError> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(Cow::Borrowed(text));
    }
    match label {
        Some(label) if WINDOWS_1252_LABELS.contains(&label) => Ok(Cow::Owned(
            bytes.iter().map(|&byte| windows1252_char(byte)).collect(),
        )),
        Some(label) => Err(ToolError::Unsupported(format!(
            "response is not UTF-8 text (charset={label})"
        ))),
        None => Err(ToolError::Unsupported("response is not UTF-8 text".into())),
    }
}

fn windows1252_char(byte: u8) -> char {
    match byte {
        0x80..=0x9F => HIGH_CONTROLS[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_u_164_labels_are_read_from_the_content_type() {
        assert_eq!(
            label("text/html; charset=ISO-8859-1").as_deref(),
            Some("iso-8859-1")
        );
        assert_eq!(
            label("text/html;charset=\"windows-1252\"").as_deref(),
            Some("windows-1252")
        );
        assert_eq!(
            label("text/plain; format=flowed; Charset = Latin1 ").as_deref(),
            Some("latin1")
        );
        assert_eq!(label("text/html"), None);
        assert_eq!(label("text/html; charset="), None);
        assert_eq!(label("text/html; charset=a b"), None);
        assert_eq!(
            label(&format!("text/html; charset={}", "x".repeat(41))),
            None
        );
    }

    #[test]
    fn tool_u_164_windows_1252_maps_every_byte() {
        // The 27 assigned high controls differ from Latin-1; the 5 unassigned keep their control code; the rest are
        // the byte's own code point.
        let changed =
            (0x80..=0x9F_u8).filter(|&byte| u32::from(windows1252_char(byte)) != u32::from(byte));
        assert_eq!(changed.count(), 27);
        for byte in [0x81_u8, 0x8D, 0x8F, 0x90, 0x9D] {
            assert_eq!(u32::from(windows1252_char(byte)), u32::from(byte));
        }
        assert_eq!(windows1252_char(0x80), '€');
        assert_eq!(windows1252_char(0x93), '\u{201C}');
        assert_eq!(windows1252_char(0x9F), 'Ÿ');
        assert_eq!(windows1252_char(b'a'), 'a');
        assert_eq!(windows1252_char(0xE9), 'é');
        assert_eq!(windows1252_char(0xFF), 'ÿ');
    }

    #[test]
    fn tool_u_164_valid_utf8_wins_and_other_charsets_are_named() -> Result<(), ToolError> {
        assert_eq!(decode("café".as_bytes(), Some("iso-8859-1"))?, "café");
        assert_eq!(decode(b"caf\xE9", Some("latin1"))?, "café");
        assert_eq!(
            decode(b"\x93quoted\x94", Some("us-ascii"))?,
            "\u{201C}quoted\u{201D}"
        );
        assert_eq!(
            decode(b"caf\xE9", Some("shift_jis")),
            Err(ToolError::Unsupported(
                "response is not UTF-8 text (charset=shift_jis)".into()
            ))
        );
        assert_eq!(
            decode(b"caf\xE9", None),
            Err(ToolError::Unsupported("response is not UTF-8 text".into()))
        );
        Ok(())
    }
}
