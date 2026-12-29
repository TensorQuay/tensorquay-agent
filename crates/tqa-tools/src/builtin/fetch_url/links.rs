//! The addresses listed under a page's text. html2text percent-codes nearly every sign of them since 0.17.5
//! (RUSTSEC-2026-0736), `?`, `&` and `%` too, so an ordinary address no longer works when it is copied. Here only what
//! a terminal could obey is coded; everything else stays as the page writes it.
use html2text::render::{PlainDecorator, TaggedLine, TextDecorator};
use std::fmt::Write;

/// The library's plain text, with addresses of our own.
#[derive(Clone)]
pub(super) struct Decorator(PlainDecorator);

impl Decorator {
    pub(super) fn new() -> Self {
        Self(PlainDecorator::new())
    }
}

type Annotation = <PlainDecorator as TextDecorator>::Annotation;

impl TextDecorator for Decorator {
    type Annotation = Annotation;

    fn decorate_link_start(&mut self, url: &str) -> (String, Annotation) {
        self.0.decorate_link_start(url)
    }
    fn decorate_link_end(&mut self) -> String {
        self.0.decorate_link_end()
    }
    fn decorate_em_start(&self) -> (String, Annotation) {
        self.0.decorate_em_start()
    }
    fn decorate_em_end(&self) -> String {
        self.0.decorate_em_end()
    }
    fn decorate_strong_start(&self) -> (String, Annotation) {
        self.0.decorate_strong_start()
    }
    fn decorate_strong_end(&self) -> String {
        self.0.decorate_strong_end()
    }
    fn decorate_strikeout_start(&self) -> (String, Annotation) {
        self.0.decorate_strikeout_start()
    }
    fn decorate_strikeout_end(&self) -> String {
        self.0.decorate_strikeout_end()
    }
    fn decorate_code_start(&self) -> (String, Annotation) {
        self.0.decorate_code_start()
    }
    fn decorate_code_end(&self) -> String {
        self.0.decorate_code_end()
    }
    fn decorate_preformat_first(&self) -> Annotation {
        self.0.decorate_preformat_first();
    }
    fn decorate_preformat_cont(&self) -> Annotation {
        self.0.decorate_preformat_cont();
    }
    fn decorate_image(&mut self, src: &str, title: &str) -> (String, Annotation) {
        self.0.decorate_image(src, title)
    }
    fn header_prefix(&self, level: usize) -> String {
        self.0.header_prefix(level)
    }
    fn quote_prefix(&self) -> String {
        self.0.quote_prefix()
    }
    fn unordered_item_prefix(&self) -> String {
        self.0.unordered_item_prefix()
    }
    fn ordered_item_prefix(&self, number: i64) -> String {
        self.0.ordered_item_prefix(number)
    }
    fn make_subblock_decorator(&self) -> Self {
        self.clone()
    }
    fn finalise(&mut self, urls: Vec<String>) -> Vec<TaggedLine<Annotation>> {
        let addresses = urls.iter().map(|url| address(&as_written(url))).collect();
        self.0.finalise(addresses)
    }
}

/// Takes the library's coding off again. It codes every `%` too, so one decoding gives exactly the page's own address.
fn as_written(url: &str) -> String {
    let mut bytes = Vec::with_capacity(url.len());
    let mut rest = url.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let coded = (first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        bytes.push(coded.unwrap_or(first));
        rest = if coded.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8(bytes).unwrap_or_else(|_| url.to_owned())
}

/// The address with its control characters percent-coded. Tabs and line ends are left out, as a browser does.
fn address(written: &str) -> String {
    let mut address = String::with_capacity(written.len());
    for character in written.chars() {
        if matches!(character, '\t' | '\n' | '\r') {
            continue;
        }
        if character.is_control() {
            for byte in character.encode_utf8(&mut [0; 4]).bytes() {
                // Writing to a string never fails.
                let _ = write!(address, "%{byte:02X}");
            }
        } else {
            address.push(character);
        }
    }
    address
}
