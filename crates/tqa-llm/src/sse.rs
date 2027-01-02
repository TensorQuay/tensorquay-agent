//! Incremental, bounded SSE framing shared by the protocol adapters; UTF-8 is decoded only after
//! a complete line arrives. Each protocol maps data records to chunks through its [`Wire`].

mod stream;

pub(crate) use stream::response_stream;

use crate::{LlmError, StreamChunk, StreamLimitKind};
use bytes::{Buf as _, Bytes};

/// A protocol's mapping from SSE data records to provider-independent chunks.
pub(crate) trait Wire: Send {
    /// Maps one complete data record.
    fn data(&mut self, data: &str) -> Result<Vec<StreamChunk>, LlmError>;
    /// Whether the terminal record arrived; nothing after it is read.
    fn done(&self) -> bool;
    /// Whether the model opened a tool call, for a protocol whose calls are handed on whole: their pieces come as no
    /// chunk, and a long call may take longer than the limit for the first word (LLM-U-068).
    fn calling(&self) -> bool {
        false
    }
}

/// So many pieces that the server held back are a model that writes: a parser that keeps a long call to itself sends one
/// for each token. As a sign of life every five seconds they are 300 under the longest limit for the first word, 25 minutes.
const WITHHELD_WORD: u32 = 400;

pub(crate) struct Decoder<W> {
    line: Vec<u8>,
    data: String,
    event_bytes: usize,
    maximum: usize,
    wire: W,
    withheld: u32,
    pub done: bool,
    /// The model wrote its first word: text, a thought or a tool call. What only says that the server lives is none.
    pub worded: bool,
}

#[cfg(test)]
impl<W: Wire + Default> Decoder<W> {
    pub fn new(maximum: usize) -> Self {
        Self::with_wire(maximum, W::default())
    }
}

impl<W: Wire> Decoder<W> {
    pub fn with_wire(maximum: usize, wire: W) -> Self {
        Self {
            line: Vec::new(),
            data: String::new(),
            event_bytes: 0,
            maximum,
            wire,
            withheld: 0,
            done: false,
            worded: false,
        }
    }

    pub fn decode(&mut self, input: &mut Bytes) -> Result<Vec<StreamChunk>, LlmError> {
        while input.has_remaining() && !self.done {
            if self.event_bytes >= self.maximum {
                return Err(LlmError::StreamLimit {
                    which: StreamLimitKind::SseEvent,
                    max: self.maximum,
                });
            }
            self.event_bytes += 1;
            let byte = input.get_u8();
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if let Some(chunks) = self.complete_line()? {
                return Ok(chunks);
            }
        }
        Ok(Vec::new())
    }

    fn complete_line(&mut self) -> Result<Option<Vec<StreamChunk>>, LlmError> {
        let line = std::mem::take(&mut self.line);
        let line = std::str::from_utf8(&line)
            .map_err(|_| LlmError::Malformed("SSE line contains invalid UTF-8".into()))?
            .trim_end_matches('\r');
        if line.is_empty() {
            self.event_bytes = 0;
            if self.data.is_empty() {
                return Ok(None);
            }
            let data = std::mem::take(&mut self.data);
            let mut chunks = self.wire.data(&data)?;
            self.done = self.wire.done();
            if chunks.contains(&StreamChunk::Withheld) {
                self.withheld = self.withheld.saturating_add(1);
            }
            let shown = self.worded || chunks.iter().any(StreamChunk::is_word);
            self.worded = shown || self.wire.calling() || self.withheld >= WITHHELD_WORD;
            if self.worded && !shown {
                // Begun out of sight: whoever reads the chunks can't tell it from silence, so it is said.
                chunks.push(StreamChunk::Begun);
            }
            return Ok(Some(chunks));
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        if field == "data" {
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
        Ok(None)
    }
}
