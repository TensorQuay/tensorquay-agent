//! Sound media types recognised from content, never from a file name, and how long a sound is by its own headers.

use crate::MAX_SOUND_SECONDS;

/// A sound format a model may be given on routes with `hearing`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AudioMediaType {
    /// WAV: PCM in a RIFF container.
    Wav,
    /// MPEG audio, layer III.
    Mp3,
    /// AAC or ALAC in an MPEG-4 audio container.
    M4a,
    /// Opus or Vorbis in an Ogg container: a messaging app's voice message.
    Ogg,
    /// Free Lossless Audio Codec.
    Flac,
}

/// Bytes that must be present to recognise every supported format.
pub const AUDIO_HEADER_BYTES: usize = 12;

/// The rate Opus counts its positions in, whatever was recorded.
const OPUS_RATE: u32 = 48_000;
/// The byte rate a sound without a readable length counts with: a voice message's, so its length is never told short.
const UNKNOWN_BYTES_PER_SECOND: u64 = 2_000;
/// Layer III bit rates in kbit/s by index, MPEG-1 and then MPEG-2 and 2.5; 0 marks an index no file uses.
const MP3_KBITS: [[u32; 16]; 2] = [
    [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ],
    [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ],
];
/// MPEG-1 sample rates by index; MPEG-2 halves them and MPEG-2.5 quarters them.
const MP3_RATES: [u32; 3] = [44_100, 48_000, 32_000];

impl AudioMediaType {
    /// Recognises a whole MPEG-4 file with a general brand (some phones' recorders write `mp42` or `isom`) as sound: it
    /// has a sound track and no picture track. [`Self::from_header`] can't tell, so only `ftyp` files need asking.
    #[must_use]
    pub fn from_tracks(bytes: &[u8]) -> Option<Self> {
        if bytes.get(4..8) != Some(b"ftyp".as_slice()) {
            return None;
        }
        let (mut sound, mut at) = (false, 0);
        while let Some(found) = bytes.get(at..).and_then(|rest| find(rest, b"hdlr")) {
            at += found + 4;
            // After the box's name: its version and flags, a field no file uses, then the track's kind.
            match bytes.get(at + 8..at + 12) {
                Some(b"soun") => sound = true,
                Some(b"vide") => return None,
                _ => {}
            }
        }
        sound.then_some(Self::M4a)
    }

    /// Returns the media type name used in data URLs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wav => "audio/wav",
            Self::Mp3 => "audio/mpeg",
            Self::M4a => "audio/mp4",
            Self::Ogg => "audio/ogg",
            Self::Flac => "audio/flac",
        }
    }

    /// Returns the short format name Chat Completions uses.
    #[must_use]
    pub const fn format(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
            Self::Ogg => "ogg",
            Self::Flac => "flac",
        }
    }

    /// Recognises a supported format from the first bytes of a file, or returns `None`. An MPEG-4 file counts only when
    /// it calls itself audio: its other brands may be films.
    #[must_use]
    pub fn from_header(header: &[u8]) -> Option<Self> {
        let at = |from: usize, word: &[u8]| {
            header
                .get(from..)
                .is_some_and(|rest| rest.starts_with(word))
        };
        if at(0, b"RIFF") && at(8, b"WAVE") {
            Some(Self::Wav)
        } else if at(0, b"OggS\0") {
            Some(Self::Ogg)
        } else if at(0, b"fLaC") {
            Some(Self::Flac)
        } else if at(4, b"ftypM4A ") || at(4, b"ftypM4B ") {
            Some(Self::M4a)
        } else if id3(header) || Mp3Frame::read(header).is_some() {
            Some(Self::Mp3)
        } else {
            None
        }
    }

    /// The whole seconds `bytes` play for, rounded up and at least 1: from the file's own headers, or, when they don't
    /// say, a guess from its size that is rather too long. A guess is at most [`MAX_SOUND_SECONDS`]: it never says that a
    /// sound is too long.
    #[must_use]
    pub fn seconds(self, bytes: &[u8]) -> u32 {
        let known = match self {
            Self::Wav => wav_seconds(bytes),
            Self::Mp3 => mp3_seconds(bytes),
            Self::M4a => m4a_seconds(bytes),
            Self::Ogg => ogg_seconds(bytes),
            Self::Flac => flac_seconds(bytes),
        };
        let seconds = known.unwrap_or_else(|| {
            let guess = length(bytes).div_ceil(UNKNOWN_BYTES_PER_SECOND);
            guess.min(MAX_SOUND_SECONDS.into())
        });
        u32::try_from(seconds.max(1)).unwrap_or(u32::MAX)
    }
}

fn length(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

/// `count` at `rate` a second, in whole seconds rounded up; `None` at rate 0, and for a count of 0, which recorders that
/// write as they go leave in the header.
fn whole(count: u64, rate: u64) -> Option<u64> {
    (rate > 0 && count > 0).then(|| count.div_ceil(rate))
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn big(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(u32::from_be_bytes)
}

fn little(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(u32::from_le_bytes)
}

fn index(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

fn find(bytes: &[u8], word: &[u8]) -> Option<usize> {
    bytes.windows(word.len()).position(|part| part == word)
}

/// An `ID3v2` tag: its version bytes are small numbers, so a text that starts with the letters isn't one.
fn id3(header: &[u8]) -> bool {
    header.starts_with(b"ID3") && matches!(header.get(3..5), Some([2..=4, 0..=15]))
}

/// The `data` chunk's length by the `fmt ` chunk's byte rate. A recorder that didn't finish leaves 0 or a length past the
/// file's end; what is there counts.
fn wav_seconds(bytes: &[u8]) -> Option<u64> {
    let (mut at, mut rate) = (AUDIO_HEADER_BYTES, 0_u32);
    loop {
        let name: [u8; 4] = array(bytes, at)?;
        let size = little(bytes, at + 4)?;
        let body = at + 8;
        match &name {
            b"fmt " => rate = little(bytes, body + 8)?,
            b"data" => {
                let there = length(bytes.get(body..)?);
                let claimed = if size == 0 { there } else { size.into() };
                return whole(claimed.min(there), rate.into());
            }
            _ => {}
        }
        // A chunk of an odd length has one byte of padding.
        at = body
            .checked_add(index(size))?
            .checked_add(index(size % 2))?;
    }
}

/// The position the last page names, by the rate the first one does.
fn ogg_seconds(bytes: &[u8]) -> Option<u64> {
    let first = bytes.get(..512.min(bytes.len()))?;
    let rate = if find(first, b"OpusHead").is_some() {
        OPUS_RATE
    } else {
        little(bytes, find(first, b"\x01vorbis")? + 12)?
    };
    let last = bytes.windows(4).rposition(|part| part == b"OggS")?;
    let position = array(bytes, last + 6).map(i64::from_le_bytes)?;
    whole(u64::try_from(position).ok()?, u64::from(rate))
}

/// The samples and rate of the STREAMINFO block, which is always first; 0 samples means the encoder didn't know.
fn flac_seconds(bytes: &[u8]) -> Option<u64> {
    let packed = array(bytes, 18).map(u64::from_be_bytes)?;
    whole(packed & 0xF_FFFF_FFFF, packed >> 44)
}

/// The movie header's duration by its time scale; all ones say that it isn't known.
fn m4a_seconds(bytes: &[u8]) -> Option<u64> {
    let at = find(bytes, b"mvhd")?;
    if bytes.get(at + 4) == Some(&1) {
        let duration = array(bytes, at + 28).map(u64::from_be_bytes);
        let duration = duration.filter(|duration| *duration != u64::MAX)?;
        return whole(duration, u64::from(big(bytes, at + 24)?));
    }
    let duration = big(bytes, at + 20).filter(|duration| *duration != u32::MAX)?;
    whole(duration.into(), big(bytes, at + 16)?.into())
}

/// One layer III frame's header.
#[derive(Clone, Copy)]
struct Mp3Frame {
    bits_per_second: u32,
    rate: u32,
    samples: u32,
}

impl Mp3Frame {
    /// The header at the start of `bytes`: the sync bits, layer III, and values a file may have. A UTF-16 text's mark
    /// and an AAC stream share the first bits only.
    fn read(bytes: &[u8]) -> Option<Self> {
        let [sync, kind, rates] = array(bytes, 0)?;
        let version = (kind >> 3) & 3;
        if sync != 0xFF || kind < 0xE0 || (kind >> 1) & 3 != 1 || version == 1 {
            return None;
        }
        let mpeg1 = version == 3;
        let kbits = MP3_KBITS[usize::from(!mpeg1)][usize::from(rates >> 4)];
        let rate = *MP3_RATES.get(usize::from((rates >> 2) & 3))?;
        let divided = match version {
            3 => rate,
            2 => rate / 2,
            _ => rate / 4,
        };
        (kbits > 0).then_some(Self {
            bits_per_second: kbits * 1000,
            rate: divided,
            samples: if mpeg1 { 1152 } else { 576 },
        })
    }
}

/// The frames the first frame's Xing or Info note counts, or the rest of the file at the first frame's bit rate.
fn mp3_seconds(bytes: &[u8]) -> Option<u64> {
    let tag = if id3(bytes) {
        let [a, b, c, d] = array(bytes, 6)?.map(|byte: u8| u32::from(byte & 0x7F));
        10 + index((a << 21) | (b << 14) | (c << 7) | d)
    } else {
        0
    };
    // Some writers pad after the tag; a frame starts within the next few KiB or the length stays a guess.
    let audio = bytes.get(tag..)?;
    let window = audio.get(..4096.min(audio.len()))?;
    let (start, frame) =
        (0..window.len()).find_map(|at| Some((at, Mp3Frame::read(&window[at..])?)))?;
    let audio = &audio[start..];
    let head = audio.get(..64.min(audio.len()))?;
    let counted = find(head, b"Xing")
        .or_else(|| find(head, b"Info"))
        .filter(|at| big(head, at + 4).is_some_and(|flags| flags & 1 == 1))
        .and_then(|at| big(head, at + 8))
        .filter(|frames| *frames > 0);
    if let Some(frames) = counted {
        return whole(
            u64::from(frames) * u64::from(frame.samples),
            u64::from(frame.rate),
        );
    }
    whole(length(audio) * 8, u64::from(frame.bits_per_second))
}
