//! GW-U-317: an upstream's answer goes on without the credential its request carried, in any usual spelling and however
//! the body is cut, and every other byte stays. GW-U-318: nothing waits that can't become a match, and what it costs.
use super::{Credential, Stream, compressed};
use axum::http::{HeaderMap, HeaderValue};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use proptest::prelude::*;
use secrecy::SecretString;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Made up, of no known form, with the characters that regular expressions, JSON and URLs treat specially.
const KEY: &str = "plum-tree/47+garden=\"x";

fn credential(key: &str) -> Result<Credential, Box<dyn std::error::Error>> {
    Ok(Credential::of(Some(&SecretString::from(key))).ok_or("nothing to look for")?)
}

/// `body` as it goes on, cut before each of `cuts`.
fn streamed(credential: &Credential, body: &[u8], cuts: &[usize]) -> Vec<u8> {
    let mut stream = credential.clone().stream();
    let mut out = Vec::new();
    let mut from = 0;
    for cut in cuts.iter().copied().chain([body.len()]) {
        let cut = cut.clamp(from, body.len());
        out.extend(stream.push(&body[from..cut]));
        from = cut;
    }
    out.extend(stream.finish());
    out
}

/// The key as upstreams write it: each character plain, escaped in JSON or percent-encoded, mixed, and in base64.
fn spellings() -> Vec<String> {
    let every = |write: fn(usize, u8) -> String| -> String {
        KEY.bytes()
            .enumerate()
            .map(|(index, byte)| write(index, byte))
            .collect()
    };
    vec![
        KEY.to_owned(),
        KEY.replace('"', "\\\""),
        KEY.replace('"', "\\\"").replace('/', "\\/"),
        // JSON inside JSON.
        KEY.replace('"', "\\\\\\\"").replace('/', "\\\\/"),
        every(|_, byte| format!("\\u{byte:04x}")),
        every(|_, byte| format!("\\\\u{byte:04X}")),
        every(|_, byte| format!("%{byte:02X}")),
        every(|_, byte| format!("%{byte:02x}")),
        KEY.replace('/', "%2F")
            .replace('+', "\\u002b")
            .replace('"', "\\\""),
        every(|index, byte| match index % 3 {
            0 => format!("%{byte:02X}"),
            1 => format!("\\u{byte:04x}"),
            _ => char::from(byte).to_string(),
        }),
        STANDARD.encode(KEY),
        STANDARD.encode(KEY).replace('/', "\\/").replace('+', "%2B"),
        URL_SAFE_NO_PAD.encode(KEY),
    ]
}

// TEST: GW-U-317
#[test]
fn gw_u_317_every_spelling_goes_and_the_words_around_it_stay() -> TestResult {
    let credential = credential(KEY)?;
    for spelling in spellings() {
        let body = format!("Key: {spelling}, refused. {spelling}{spelling}");
        assert_eq!(
            credential.text(&body),
            "Key: [redacted], refused. [redacted][redacted]",
            "{spelling}"
        );
    }
    // Inside a longer blob what only the key decides goes, at each of the three positions.
    for before in ["Bearer ", "user:", "me:"] {
        let blob = STANDARD.encode(format!("{before}{KEY}"));
        let out = credential.text(&blob);
        assert!(out.contains("[redacted]"), "{before}: {out}");
        assert!(out.len() < "[redacted]".len() + 16, "{before}: {out}");
    }
    Ok(())
}

// TEST: GW-U-317
#[test]
fn gw_u_317_a_body_cut_anywhere_goes_on_the_same() -> TestResult {
    let credential = credential(KEY)?;
    for spelling in spellings() {
        let body = format!("a plum, \\n% pl{spelling}plum-tree/4\\u007{spelling}.");
        let expected = "a plum, \\n% pl[redacted]plum-tree/4\\u007[redacted].";
        let bytes = body.as_bytes();
        for cut in 0..=bytes.len() {
            let out = streamed(&credential, bytes, &[cut]);
            assert_eq!(String::from_utf8(out)?, expected, "{spelling} at {cut}");
        }
        let each: Vec<usize> = (0..bytes.len()).collect();
        let out = streamed(&credential, bytes, &each);
        assert_eq!(String::from_utf8(out)?, expected, "{spelling} byte by byte");
    }
    Ok(())
}

// TEST: GW-U-317
#[test]
fn gw_u_317_a_keys_own_backslash_and_percent_sign_are_read_every_way() -> TestResult {
    for key in ["ab%2Fcd\\ef%gh\\\\ij", "%%%%\\\\\\\\%%%%\\\\\\\\"] {
        let credential = credential(key)?;
        let json = serde_json::to_string(key)?;
        let percent = key
            .bytes()
            .map(|byte| format!("%{byte:02X}"))
            .collect::<Vec<_>>()
            .concat();
        for spelling in [key, &json[1..json.len() - 1], &percent] {
            let body = format!("<{spelling}>");
            for cut in 0..=body.len() {
                let out = streamed(&credential, body.as_bytes(), &[cut]);
                assert_eq!(
                    String::from_utf8(out)?,
                    "<[redacted]>",
                    "{spelling} at {cut}"
                );
            }
        }
    }
    Ok(())
}

// TEST: GW-U-317
#[test]
fn gw_u_317_a_short_key_is_an_ordinary_word() -> TestResult {
    let of = |key: &str| Credential::of(Some(&SecretString::from(key)));
    assert!(Credential::of(None).is_none());
    for short in ["", "x", "ollama", "1234567"] {
        assert!(of(short).is_none(), "{short}");
    }
    // Eight to fifteen characters go out of an error and stay in a normal answer; from sixteen on they go out of both.
    for (key, in_success) in [
        ("12345678", false),
        ("lm-studio-12345", false),
        ("lm-studio-123456", true),
    ] {
        let credential = credential(key)?;
        let failed = credential.clone().within(false).ok_or("an error")?;
        assert_eq!(failed.text(&format!("<{key}>")), "<[redacted]>");
        assert_eq!(credential.within(true).is_some(), in_success, "{key}");
    }
    Ok(())
}

// TEST: GW-U-317
#[test]
fn gw_u_317_an_upstream_that_cuts_its_own_text_inside_the_key_gives_no_part_of_it() -> TestResult {
    let credential = credential(KEY)?;
    for length in 1..KEY.len() {
        let body = format!("Key: {}", &KEY[..length]);
        let expected = if length < 8 {
            body.clone()
        } else {
            "Key: [redacted]".to_owned()
        };
        assert_eq!(credential.text(&body), expected);
        assert_eq!(
            streamed(&credential, body.as_bytes(), &[7]),
            expected.as_bytes()
        );
    }
    // A body that breaks off: what was held never goes out.
    let mut stream = credential.stream();
    assert_eq!(stream.push(b"Key: plum-tree"), b"Key: ");
    stream.broken();
    assert_eq!(stream.finish(), b"");
    Ok(())
}

// TEST: GW-U-317
#[test]
fn gw_u_317_headers_lose_the_key_and_the_length() -> TestResult {
    let mut headers = HeaderMap::new();
    headers.insert("content-length", HeaderValue::from_static("12"));
    headers.insert("retry-after", HeaderValue::from_static("7"));
    headers.insert("cache-control", HeaderValue::from_str(&format!("x={KEY}"))?);
    credential(KEY)?.headers(&mut headers);
    assert_eq!(headers.len(), 2);
    assert_eq!(headers["retry-after"], "7");
    assert_eq!(headers["cache-control"], "x=[redacted]");
    assert!(!compressed(&headers));
    for (encoding, expected) in [
        ("identity", false),
        ("Identity", false),
        ("gzip", true),
        ("", false),
    ] {
        headers.insert("content-encoding", HeaderValue::from_static(encoding));
        assert_eq!(compressed(&headers), expected, "{encoding}");
    }
    Ok(())
}

proptest! {
    // TEST: GW-U-317
    #[test]
    fn gw_u_317_any_text_and_any_cuts_give_what_the_whole_text_gives(
        parts in proptest::collection::vec("[plum\\-\\\\%u0\"/ é]{0,12}", 1..6),
        chosen in 0_usize..13,
        cuts in proptest::collection::vec(0_usize..200, 0..8),
    ) {
        let credential = credential(KEY).map_err(|error| TestCaseError::fail(error.to_string()))?;
        // Without the key nothing changes: a beginning shorter than eight characters is no match.
        let plain = format!("{}.", parts.concat());
        prop_assert_eq!(credential.text(&plain), plain);
        let spelling = &spellings()[chosen];
        let body = parts.join(&format!(" {spelling} "));
        let mut cuts = cuts;
        cuts.sort_unstable();
        let whole = credential.bytes(body.as_bytes());
        prop_assert_eq!(streamed(&credential, body.as_bytes(), &cuts), whole.clone());
        let whole = String::from_utf8_lossy(&whole).into_owned();
        prop_assert!(!whole.contains(spelling.as_str()), "{}", whole);
        prop_assert_eq!(whole, parts.join(" [redacted] "));
    }
}

/// Whether `piece` leaves with nothing waiting.
fn leaves_whole(stream: &mut Stream, piece: &str) -> bool {
    stream.push(piece.as_bytes()) == piece.as_bytes() && stream.waiting() == 0
}

// TEST: GW-U-318
#[test]
fn gw_u_318_ordinary_words_and_whole_events_never_wait() -> TestResult {
    let mut stream = credential(KEY)?.stream();
    for piece in [
        "data: {\"choices\":[{\"delta\":{\"content\":\"a plum\"}}]}\n\n",
        "data: {\"text\":\"plum-tree/47+garden\"}\n\n",
        "data: {\"text\":\"C:\\\\plum and 100%\\n\"}\r\n\r\n",
        ": keep-alive\n\n",
        "Hello, ",
        "world",
    ] {
        assert!(leaves_whole(&mut stream, piece), "{piece}");
    }
    // Only the beginning of a match waits, and it goes on as soon as it isn't one.
    assert_eq!(stream.push(b"a plum-tr"), b"a ");
    assert_eq!(stream.waiting(), 7);
    assert_eq!(stream.push(b"ain"), b"plum-train");
    assert_eq!(stream.waiting(), 0);
    Ok(())
}

// TEST: GW-U-318
#[test]
fn gw_u_318_the_keys_beginning_at_every_pieces_end_lets_nothing_grow() -> TestResult {
    let credential = credential(KEY)?;
    // Escaped as long as it can be, it is the longest thing that ever waits.
    let longest = KEY.len() * (super::MAX_ESCAPES + "u0000".len());
    let escaped = KEY
        .bytes()
        .map(|byte| format!("\\u{byte:04x}"))
        .collect::<Vec<_>>()
        .concat();
    for end in [
        "plum-tree/47+garden=",
        &escaped[..escaped.len() - 1],
        "\\",
        "%",
        "%7",
    ] {
        let mut stream = credential.clone().stream();
        let piece = format!("some words {end}");
        let mut out = Vec::new();
        for _ in 0..20_000 {
            out.extend(stream.push(piece.as_bytes()));
            assert_eq!(stream.waiting(), end.len(), "{end}");
            assert!(stream.waiting() <= longest);
        }
        out.extend(stream.push(b"."));
        assert_eq!(stream.waiting(), 0, "{end}");
        assert!(
            out == format!("{}.", piece.repeat(20_000)).into_bytes(),
            "{end}"
        );
    }
    Ok(())
}

#[cfg(debug_assertions)]
thread_local! {
    static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts for [`looks`]. Not in a release build, where the measurement below times the code as it ships.
#[cfg(debug_assertions)]
pub(super) fn looked(bytes: usize) {
    LOOKED.set(LOOKED.get() + bytes);
}

/// How often a byte is looked at while `text` goes through whole and unchanged.
#[cfg(debug_assertions)]
fn looks(credential: &Credential, text: &str) -> usize {
    LOOKED.set(0);
    assert!(credential.text(text) == text, "the text changed");
    LOOKED.get()
}

// TEST: GW-U-318
#[cfg(debug_assertions)]
#[test]
fn gw_u_318_a_text_costs_a_bounded_number_of_looks_a_byte() -> TestResult {
    let credential = credential(KEY)?;
    // Nothing in it begins the key in any spelling: one pass.
    let plain = ". ".repeat(1 << 19);
    assert_eq!(looks(&credential, &plain), plain.len());
    // The key's beginnings, ever longer, and long runs of what begins an escape or the key.
    let begun: String = (1..KEY.len()).map(|length| &KEY[..length]).collect();
    for piece in ["\\", "%", "%7", "p", begun.as_str()] {
        let text = piece.repeat((16 << 10) / piece.len()) + ".";
        let looks = looks(&credential, &text);
        assert!(
            looks <= 12 * text.len(),
            "{piece}: {looks} looks at {} bytes",
            text.len()
        );
    }
    Ok(())
}

// TEST: GW-U-318
#[test]
fn gw_u_318_a_key_after_a_long_run_is_found() -> TestResult {
    let credential = credential(KEY)?;
    // A key right after a long run is still found, whatever escapes its first character.
    let run = "\\".repeat(20);
    for first in ["p", "\\u0070"] {
        let out = credential.text(&format!("{run}{first}{}", &KEY[1..]));
        assert!(
            out.ends_with("[redacted]") && out.len() <= run.len() + "[redacted]".len(),
            "{out}"
        );
    }
    Ok(())
}

// TEST: GW-U-318
/// Only in a release build, so in no ordinary suite: the integration's performance step runs it, on an idle machine.
#[cfg(not(debug_assertions))]
#[test]
#[ignore = "a measurement: run alone, with --release"]
fn gw_u_318_a_megabyte_costs_less_than_five_milliseconds() -> TestResult {
    use std::io::Write as _;
    let event = "data: {\"id\":\"c-1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\" the next few words\"}}]}\n\n";
    let key = "plum-tree-47-garden-gate-by-the-river";
    let begun: String = (1..key.len()).map(|length| &key[..length]).collect();
    for (name, text) in [("events", event), ("beginnings of the key", begun.as_str())] {
        let body = text.repeat((8 << 20) / text.len());
        let credential = credential(key)?;
        let mut best = f64::MAX;
        for _ in 0..5 {
            let mut stream = credential.clone().stream();
            let started = std::time::Instant::now();
            let mut length = 0;
            for piece in body.as_bytes().chunks(event.len()) {
                length += stream.push(piece).len();
            }
            length += stream.finish().len();
            best = best.min(started.elapsed().as_secs_f64() * 1000.0 / 8.0);
            assert!(length > 0);
        }
        writeln!(std::io::stderr(), "{name}: {best:.2} ms per MB")?;
        assert!(best < 5.0, "{name}: {best:.2} ms per MB");
    }
    Ok(())
}
