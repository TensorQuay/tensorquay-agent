//! The route check's senses (GW-U-314): a route that says its model sees gets a picture of two colours, and one that says
//! it hears a few beeps. A server may answer 200 and drop either without a word, so only the right answer counts: a
//! wrong one, and "none", both mean the model didn't get it. The colours and the count follow the check's own random
//! value, so a guess rarely passes. Nothing is asked on a route without the setting.
use super::probe::{
    Check, Failure, Observation, Probe, bounded, exchange_with_room, fail, output_tokens,
};
use serde::Serialize;
use tqa_llm::{CompletionRequest, ContentPart, Message, Role, Route};
use tqa_types::{AudioMediaType, ImageMediaType};

/// The model didn't name the picture's colours: its server left the picture out, or it can't see.
const PICTURES_NOT_SEEN: &str = "pictures_not_seen";
/// The model didn't count the beeps: its server left the sound out, or it can't hear.
const SOUND_NOT_HEARD: &str = "sound_not_heard";

/// The questions. The stacks' fake model knows them by these words and answers from the bytes it was sent (tqa-testkit
/// `standalone/route_check.rs`, TK-U-064): change both together.
const PICTURE_QUESTION: &str = "Connectivity test. The picture's left half has one colour and its right half another, each one of \
     red, green, blue, yellow, black and white. Answer with the two colours only, left first. If there is no picture, \
     answer none.";
const SOUND_QUESTION: &str = "Connectivity test. How many beeps are in the sound? Answer with the number only. If there is no sound, answer \
     none.";

/// What the check found out about the two senses; one that wasn't asked for isn't said.
#[derive(Debug, Default, Serialize)]
pub(super) struct Senses {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<Check>,
}

impl Senses {
    /// What `route` will be asked.
    pub(super) fn declared(route: &Route) -> Self {
        Self {
            pictures: route.vision.then_some(Check::NotRun),
            sound: route.hearing.then_some(Check::NotRun),
        }
    }

    /// The time ran out during a question: it was never answered, so nothing is said about it.
    pub(super) fn unfinished(&mut self) {
        for sense in [&mut self.pictures, &mut self.sound] {
            if *sense == Some(Check::Failed) {
                *sense = Some(Check::NotRun);
            }
        }
    }
}

/// The two questions, each on a route that says yes to it, after its other checks passed.
///
/// # Errors
/// The named failure of a question that got a wrong answer, or the exchange's own (a server that refuses the picture
/// says so in its own words).
pub(super) async fn ask(
    route: &Route,
    probe: &Probe<'_>,
    observed: &mut Observation,
) -> Result<(), Failure> {
    let seed = probe.nonce.bytes().map(usize::from).sum::<usize>();
    if route.vision {
        observed.senses.pictures = Some(Check::Failed);
        let (left, right) = colours(seed);
        let picture = ContentPart::Image {
            media_type: ImageMediaType::Png,
            data: halves(left.1, right.1),
        };
        let answer = question(route, probe, observed, PICTURE_QUESTION, picture).await?;
        if !shows(&answer, [left.0, right.0]) {
            return Err(wrong(PICTURES_NOT_SEEN, &answer, probe));
        }
        observed.senses.pictures = Some(Check::Passed);
    }
    if route.hearing {
        observed.senses.sound = Some(Check::Failed);
        let count = beep_count(seed);
        let sound = ContentPart::Audio {
            media_type: AudioMediaType::Wav,
            data: beeps(count),
        };
        let answer = question(route, probe, observed, SOUND_QUESTION, sound).await?;
        if counted(&answer) != Some(count) {
            return Err(wrong(SOUND_NOT_HEARD, &answer, probe));
        }
        observed.senses.sound = Some(Check::Passed);
    }
    Ok(())
}

/// The model's words on one question with its picture or sound.
async fn question(
    route: &Route,
    probe: &Probe<'_>,
    observed: &mut Observation,
    text: &str,
    media: ContentPart,
) -> Result<String, Failure> {
    let mut request = CompletionRequest {
        messages: vec![Message {
            role: Role::User,
            content: vec![ContentPart::Text(text.into()), media],
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
        }],
        max_output: Some(output_tokens(route)),
        ..CompletionRequest::default()
    };
    Ok(exchange_with_room(route, probe, &mut request, observed)
        .await?
        .text)
}

/// The failure with what the model answered instead, bounded and redacted.
fn wrong(code: &'static str, answer: &str, probe: &Probe<'_>) -> Failure {
    Failure {
        detail: Some(bounded(answer, probe.secret.as_ref())),
        ..fail(code)
    }
}

type Colour = (&'static str, [u8; 3]);
const COLOURS: [Colour; 6] = [
    ("red", [220, 0, 0]),
    ("green", [0, 150, 0]),
    ("blue", [0, 0, 220]),
    ("yellow", [255, 230, 0]),
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
];

/// Two different colours by the check's value.
fn colours(seed: usize) -> (Colour, Colour) {
    let left = seed % COLOURS.len();
    let step = 1 + seed / COLOURS.len() % (COLOURS.len() - 1);
    (COLOURS[left], COLOURS[(left + step) % COLOURS.len()])
}

/// The colours an answer names, in its order; a colour outside the list isn't one.
fn named(answer: &str) -> Vec<&'static str> {
    answer
        .to_ascii_lowercase()
        .split(|letter: char| !letter.is_ascii_alphabetic())
        .filter_map(|word| COLOURS.iter().find(|(name, _)| *name == word))
        .map(|(name, _)| *name)
        .collect()
}

/// Whether an answer names `pair` in its order, once or again and again, and nothing else.
fn shows(answer: &str, pair: [&str; 2]) -> bool {
    let named = named(answer);
    !named.is_empty() && named.chunks(2).all(|colours| colours == pair)
}

const SIDE: u32 = 224;
const ROW: usize = 28;

/// A PNG of `SIDE` by `SIDE` pixels, its left half in one colour and its right half in the other: one bit a pixel, two
/// palette entries, and a stored (not compressed) data stream, so it needs no picture library.
fn halves(left: [u8; 3], right: [u8; 3]) -> Vec<u8> {
    let mut rows = Vec::new();
    for _ in 0..SIDE {
        rows.push(0);
        rows.extend([0x00; ROW / 2]);
        rows.extend([0xFF; ROW / 2]);
    }
    let length = u16::try_from(rows.len()).unwrap_or(u16::MAX);
    let mut stream = vec![0x78, 0x01, 0x01];
    stream.extend(length.to_le_bytes());
    stream.extend((!length).to_le_bytes());
    stream.extend(&rows);
    stream.extend(adler(&rows).to_be_bytes());
    let mut header = [SIDE.to_be_bytes(), SIDE.to_be_bytes()].concat();
    // One bit a pixel, by palette, no interlace.
    header.extend([1, 3, 0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut png, *b"IHDR", &header);
    chunk(&mut png, *b"PLTE", &[left, right].concat());
    chunk(&mut png, *b"IDAT", &stream);
    chunk(&mut png, *b"IEND", &[]);
    png
}

fn chunk(png: &mut Vec<u8>, name: [u8; 4], data: &[u8]) {
    png.extend(u32::try_from(data.len()).unwrap_or(u32::MAX).to_be_bytes());
    let start = png.len();
    png.extend(name);
    png.extend(data);
    let sum = crc(&png[start..]);
    png.extend(sum.to_be_bytes());
}

/// PNG's CRC-32.
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            if sum & 1 == 1 {
                (sum >> 1) ^ 0xEDB8_8320
            } else {
                sum >> 1
            }
        })
    })
}

/// zlib's Adler-32.
fn adler(bytes: &[u8]) -> u32 {
    let (low, high) = bytes.iter().fold((1_u32, 0_u32), |(low, high), byte| {
        let low = (low + u32::from(*byte)) % 65_521;
        (low, (high + low) % 65_521)
    });
    (high << 16) | low
}

/// 2 to 5 beeps by the check's value.
fn beep_count(seed: usize) -> usize {
    2 + seed % 4
}

/// The number an answer names, as digits or in words; two different numbers are none. The count is never 1, so "one" is
/// only a word: "three beeps in the one sound".
fn counted(answer: &str) -> Option<usize> {
    const WORDS: [&str; 7] = ["zero", "one", "two", "three", "four", "five", "six"];
    let answer = answer.to_ascii_lowercase();
    let mut numbers = answer
        .split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter_map(|word| {
            word.parse()
                .ok()
                .or_else(|| WORDS.iter().position(|name| *name == word))
        })
        .filter(|number| *number != 1);
    let first = numbers.next()?;
    numbers.all(|number| number == first).then_some(first)
}

const RATE: u32 = 16_000;
/// Silence before the first beep, a beep, and the silence after it, in samples.
const LEAD: usize = 4_800;
const BEEP: usize = 4_000;
const GAP: usize = 5_600;
/// Samples in half a wave of a beep: about 890 Hz.
const HALF_WAVE: usize = 9;

/// A WAV of `count` clear beeps, 16 bits mono, a quarter of a second each with a longer silence between them.
fn beeps(count: usize) -> Vec<u8> {
    let mut samples = vec![0_i16; LEAD];
    for _ in 0..count {
        samples.extend((0..BEEP).map(|at| {
            if (at / HALF_WAVE).is_multiple_of(2) {
                8_000
            } else {
                -8_000
            }
        }));
        samples.extend([0_i16; GAP]);
    }
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
    let mut wav = b"RIFF".to_vec();
    wav.extend((length + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    // PCM, one channel, the rate, bytes a second, bytes a sample, bits a sample.
    wav.extend([1, 0, 1, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(length.to_le_bytes());
    wav.extend(data);
    wav
}

#[cfg(test)]
#[path = "probe_senses_tests.rs"]
mod tests;
