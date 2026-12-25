//! Upstream answers without the credential their request carried (GW-U-317): the relay, the MCP proxy, the decision
//! engines and the short titles pass every answer through here before it goes on. Found in any usual spelling, each
//! character for itself: plain, escaped in JSON or percent-encoded, and in base64, also inside a longer blob. A stream
//! is held back only where its end is the beginning of a match, so after a whole event nothing waits.
//!
//! Not found: a credential the upstream changed first (reversed, hashed, in hex) or spread over several events. A
//! second wall, not a guarantee, as for keyed hosts (ADR-0037 §6).
use axum::http::{HeaderMap, HeaderValue, header};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use secrecy::{ExposeSecret as _, SecretString, zeroize::Zeroizing};
use std::sync::Arc;

/// What stands in the credential's place: safe in JSON, a header and an event.
const REPLACEMENT: &[u8] = b"[redacted]";
/// Shorter credentials are ordinary words ("ollama", "none"): never looked for.
const MIN_LENGTH: usize = 8;
/// From this length on a credential is looked for in successful answers too; a shorter one ("lm-studio") may be a word
/// the model writes, so it goes only out of errors.
const EVERYWHERE: usize = 16;
/// The most backslashes in a row read as one escape (JSON inside JSON doubles them).
const MAX_ESCAPES: usize = 8;

/// A credential's patterns, the plain one and its base64 forms.
struct Patterns {
    each: Vec<Zeroizing<Vec<u8>>>,
    /// Whether a match can begin with a byte.
    begins: [bool; 256],
    length: usize,
}

/// What to look for in the answers to one request; cheap to clone.
#[derive(Clone)]
pub(crate) struct Credential(Arc<Patterns>);

impl Credential {
    /// The patterns of the credential a request carries; `None` when there is nothing to look for.
    pub(crate) fn of(secret: Option<&SecretString>) -> Option<Self> {
        let value = secret?.expose_secret().as_bytes();
        if value.len() < MIN_LENGTH {
            return None;
        }
        let mut each = vec![Zeroizing::new(value.to_vec())];
        for engine in [&STANDARD, &URL_SAFE_NO_PAD] {
            each.push(Zeroizing::new(engine.encode(value).into_bytes()));
            each.extend((0..3).map(|offset| fragment(engine, value, offset)));
        }
        each.sort_by(|one, other| one.as_slice().cmp(other.as_slice()));
        each.dedup_by(|one, other| one.as_slice() == other.as_slice());
        let mut begins = [false; 256];
        for first in each.iter().filter_map(|pattern| pattern.first()) {
            begins[usize::from(*first)] = true;
        }
        begins[usize::from(b'\\')] = true;
        begins[usize::from(b'%')] = true;
        Some(Self(Arc::new(Patterns {
            each,
            begins,
            length: value.len(),
        })))
    }

    /// For an answer that is a success or not: `None` when this credential isn't looked for there.
    pub(crate) fn within(self, success: bool) -> Option<Self> {
        (!success || self.0.length >= EVERYWHERE).then_some(self)
    }

    /// A whole text without the credential.
    pub(crate) fn text(&self, text: &str) -> String {
        String::from_utf8_lossy(&self.bytes(text.as_bytes())).into_owned()
    }

    /// A whole body without the credential.
    pub(crate) fn bytes(&self, bytes: &[u8]) -> Vec<u8> {
        self.0.replace(bytes, true).0
    }

    /// Headers without the credential; one that isn't a valid header afterwards is dropped. The body's length is no
    /// longer known, so it isn't announced.
    pub(crate) fn headers(&self, headers: &mut HeaderMap) {
        headers.remove(header::CONTENT_LENGTH);
        let mut unusable = Vec::new();
        for (name, value) in headers.iter_mut() {
            match HeaderValue::from_bytes(&self.bytes(value.as_bytes())) {
                Ok(without) => *value = without,
                Err(_) => unusable.push(name.clone()),
            }
        }
        for name in unusable {
            headers.remove(&name);
        }
    }

    /// One body, piece by piece.
    pub(crate) fn stream(self) -> Stream {
        Stream {
            credential: self,
            held: Zeroizing::new(Vec::new()),
        }
    }
}

/// Whether an answer is compressed, so nothing in it can be found; an empty header names no compression. No client
/// here asks for that, and none can read it.
pub(crate) fn compressed(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .map(HeaderValue::as_bytes)
        .any(|value| !value.is_empty() && !value.eq_ignore_ascii_case(b"identity"))
}

/// One body's pieces, and the end of the last one while it is the beginning of a match.
pub(crate) struct Stream {
    credential: Credential,
    held: Zeroizing<Vec<u8>>,
}

impl Stream {
    /// What this piece lets out; empty when all of it may still become a match.
    pub(crate) fn push(&mut self, piece: &[u8]) -> Vec<u8> {
        let patterns = &self.credential.0;
        if self.held.is_empty() {
            let (out, used) = patterns.replace(piece, false);
            self.held.extend_from_slice(&piece[used..]);
            return out;
        }
        self.held.extend_from_slice(piece);
        let (out, used) = patterns.replace(&self.held, false);
        self.held.drain(..used);
        out
    }

    /// What was held at the body's end.
    pub(crate) fn finish(&mut self) -> Vec<u8> {
        let (out, _) = self.credential.0.replace(&self.held, true);
        self.held.clear();
        out
    }

    /// The body broke off: what was held belongs to a piece that never came whole.
    pub(crate) fn broken(&mut self) {
        self.held.clear();
    }

    /// How many bytes wait (tests).
    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.held.len()
    }
}

/// Bytes looked at, which the tests count: what an answer costs mustn't depend on what it holds (GW-U-318).
#[cfg(not(all(test, debug_assertions)))]
const fn looked(_bytes: usize) {}
#[cfg(all(test, debug_assertions))]
use tests::looked;

impl Patterns {
    /// `bytes` with every match replaced; unless `last`, only up to where a match may still be going on. Returns the
    /// output and how much of `bytes` it covers.
    fn replace(&self, bytes: &[u8], last: bool) -> (Vec<u8>, usize) {
        let mut out = Vec::with_capacity(bytes.len());
        let (mut from, mut at) = (0, 0);
        while at < bytes.len() {
            looked(1);
            if !self.begins[usize::from(bytes[at])] {
                at += 1;
                continue;
            }
            let found = self.find(&bytes[at..]);
            if found.open.is_some() && !last {
                out.extend_from_slice(&bytes[from..at]);
                return (out, at);
            }
            // At the end, a beginning long enough to give the credential away goes too: the upstream cut its own text.
            let cut = found.open.is_some_and(|matched| matched >= MIN_LENGTH);
            let length = if cut {
                Some(bytes.len() - at)
            } else {
                found.whole
            };
            let Some(length) = length else {
                at += 1;
                continue;
            };
            out.extend_from_slice(&bytes[from..at]);
            out.extend_from_slice(REPLACEMENT);
            at += length;
            from = at;
        }
        out.extend_from_slice(&bytes[from..]);
        (out, at)
    }

    /// The longest pattern that `text` begins with, and whether one is still open at its end.
    fn find(&self, text: &[u8]) -> Found {
        let mut found = Found::default();
        let first = text.first();
        // Most percent signs and long runs of backslashes escape nothing: seen once here, not for each pattern.
        let escape = match first {
            Some(b'%') => text[1..].iter().take(2).all(u8::is_ascii_hexdigit),
            Some(b'\\') => backslashes(text, MAX_ESCAPES + 1) <= MAX_ESCAPES,
            _ => false,
        };
        for pattern in &self.each {
            if !escape && first != pattern.first() {
                continue;
            }
            let one = spelled(pattern, text);
            found.whole = found.whole.max(one.whole);
            found.open = found.open.max(one.open);
        }
        found
    }
}

/// How a text begins with a pattern.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Found {
    /// The length of the whole pattern as it is spelled in the text, the longest reading.
    whole: Option<usize>,
    /// The text ended inside the pattern, after this many of its characters.
    open: Option<usize>,
}

/// Reads `pattern` at the start of `text`, each character in any spelling. A pattern's own backslash or percent sign can
/// be read in several ways, so all readings still possible are followed; for every other character there is one.
fn spelled(pattern: &[u8], text: &[u8]) -> Found {
    let mut found = Found::default();
    let mut readings = Readings::at(0);
    for (matched, wanted) in pattern.iter().enumerate() {
        let mut next = Readings::default();
        for at in readings.each() {
            looked(1);
            let rest = &text[at..];
            if rest.is_empty() {
                found.open = Some(matched);
                continue;
            }
            if rest[0] == *wanted {
                next.add(at + 1);
            }
            match escaped(*wanted, rest) {
                Escape::Whole(length) => next.add(at + length),
                Escape::Open => found.open = Some(matched),
                Escape::None => {}
            }
        }
        if next.is_empty() {
            return found;
        }
        readings = next;
    }
    found.whole = readings.each().max();
    found
}

/// The places a reading may have reached, few and each once: one inline, more only for a pattern with backslashes or
/// percent signs of its own.
#[derive(Default)]
struct Readings {
    first: Option<usize>,
    more: Vec<usize>,
}

impl Readings {
    const fn at(at: usize) -> Self {
        Self {
            first: Some(at),
            more: Vec::new(),
        }
    }

    const fn is_empty(&self) -> bool {
        self.first.is_none()
    }

    fn add(&mut self, at: usize) {
        if self.first.is_none() {
            self.first = Some(at);
        } else if self.each().all(|known| known != at) {
            self.more.push(at);
        }
    }

    fn each(&self) -> impl Iterator<Item = usize> {
        self.first.into_iter().chain(self.more.iter().copied())
    }
}

/// One escaped character at the start of a text.
enum Escape {
    /// It is the one wanted, this many bytes long.
    Whole(usize),
    /// The text ends inside what may be it.
    Open,
    None,
}

/// Whether `text` begins with `wanted` escaped: `%2F`, or after backslashes itself (`\/`, `\"`, `\\`) or its number
/// (`\u002f`), in either case. JSON inside JSON doubles the backslashes, so a run of them counts as one escape.
fn escaped(wanted: u8, text: &[u8]) -> Escape {
    let number = [hex(wanted >> 4), hex(wanted & 15)];
    if text.first() == Some(&b'%') {
        return numbered(&number, &text[1..], 1);
    }
    let run = backslashes(text, MAX_ESCAPES + 1);
    if run == 0 || run > MAX_ESCAPES {
        return Escape::None;
    }
    // A backslash of the pattern's own: the run is its escape. A run that ends with the text may still grow.
    if wanted == b'\\' && run >= 2 && run < text.len() {
        return Escape::Whole(run);
    }
    match text.get(run) {
        None => Escape::Open,
        Some(b'u') => numbered(
            &[b'0', b'0', number[0], number[1]],
            &text[run + 1..],
            run + 1,
        ),
        Some(next) if *next == wanted && matches!(wanted, b'/' | b'"') => Escape::Whole(run + 1),
        Some(_) => Escape::None,
    }
}

/// How many backslashes `text` begins with, counted up to `most`: a body can hold a million in a row, and this is asked
/// again at each of them.
fn backslashes(text: &[u8], most: usize) -> usize {
    let first = &text[..most.min(text.len())];
    let run = first.iter().take_while(|byte| **byte == b'\\').count();
    looked(run + 1);
    run
}

/// Whether `text` begins with the hexadecimal `digits`, in either case, after `before` bytes of the escape.
fn numbered(digits: &[u8], text: &[u8], before: usize) -> Escape {
    let there = digits.len().min(text.len());
    if !text[..there].eq_ignore_ascii_case(&digits[..there]) {
        Escape::None
    } else if there < digits.len() {
        Escape::Open
    } else {
        Escape::Whole(before + digits.len())
    }
}

/// A hexadecimal digit.
const fn hex(value: u8) -> u8 {
    match value {
        0..=9 => b'0' + value,
        _ => b'a' + value - 10,
    }
}

/// The base64 characters that only `value` decides when it stands at byte `offset` (0 to 2) of a longer blob, as in
/// base64 of `Bearer <value>` or `user:<value>`; those at its edges mix with its neighbours' and are left out.
fn fragment(
    engine: &base64::engine::GeneralPurpose,
    value: &[u8],
    offset: usize,
) -> Zeroizing<Vec<u8>> {
    let mut blob = Zeroizing::new(vec![0; offset]);
    blob.extend_from_slice(value);
    let encoded = Zeroizing::new(engine.encode(blob.as_slice()));
    let first = (offset * 8).div_ceil(6);
    let end = (offset + value.len()) * 8 / 6;
    let own = encoded.as_bytes().get(first..end).unwrap_or_default();
    Zeroizing::new(own.to_vec())
}

#[cfg(test)]
#[path = "answer_scrub_tests.rs"]
mod tests;
