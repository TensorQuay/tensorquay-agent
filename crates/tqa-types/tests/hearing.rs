//! PROTO-U-054: sound formats known by their bytes, a sound's length from its own headers, and the route snapshot's
//! `hearing` (revision 18).
use serde_json::{Value, json};
use std::error::Error;
use tqa_types::{
    AudioMediaType, MAX_SOUND_SECONDS, PROTOCOL_REVISIONS, RouteSnapshot, protocol_schema,
};

type TestResult = Result<(), Box<dyn Error>>;

/// A WAV of `data` bytes at `rate` bytes a second, with an odd-sized chunk before its sound.
fn wav(rate: u32, claimed: u32, data: usize) -> Vec<u8> {
    let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    file.extend(8_000_u32.to_le_bytes());
    file.extend(rate.to_le_bytes());
    file.extend([2, 0, 16, 0]);
    file.extend(b"LIST\x03\0\0\0abc\0data");
    file.extend(claimed.to_le_bytes());
    file.extend(vec![0; data]);
    file
}

/// One Ogg page at `position`, holding `body`.
fn page(position: i64, body: &[u8]) -> Vec<u8> {
    let mut page = b"OggS\0\0".to_vec();
    page.extend(position.to_le_bytes());
    page.extend([0; 13]);
    page.extend(body);
    page
}

/// An MP3 at 128 kbit/s and 44.1 kHz of `size` bytes, after an ID3 tag of 200 bytes.
fn mp3(first: &[u8], size: usize) -> Vec<u8> {
    let mut file = b"ID3\x04\0\0\0\0\x01\x48".to_vec();
    file.extend([0; 200]);
    let start = file.len();
    file.extend([0xFF, 0xFB, 0x90, 0x00]);
    file.extend(first);
    file.resize(start + size, 0);
    file
}

fn flac(rate: u64, samples: u64) -> Vec<u8> {
    let mut file = b"fLaC\0\0\0\x22".to_vec();
    file.extend([0; 10]);
    file.extend(((rate << 44) | (15 << 36) | samples).to_be_bytes());
    file
}

fn m4a(scale: u32, duration: u32) -> Vec<u8> {
    let mut file =
        b"\0\0\0\x18ftypM4A \0\0\0\0M4A isom\0\0\0\x6Cmvhd\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
    file.extend(scale.to_be_bytes());
    file.extend(duration.to_be_bytes());
    file
}

// TEST: PROTO-U-054
#[test]
fn proto_u_054_a_sound_is_known_by_its_bytes() {
    use AudioMediaType::{Flac, M4a, Mp3, Ogg, Wav};
    for (header, expected) in [
        (b"RIFF\x24\0\0\0WAVE".as_slice(), Some(Wav)),
        (b"OggS\0\x02\0\0\0\0\0\0", Some(Ogg)),
        (b"fLaC\0\0\0\x22\0\0\0\0", Some(Flac)),
        (b"\0\0\0\x18ftypM4A ", Some(M4a)),
        (b"ID3\x04\0\0\0\0\0\x0A\0\0", Some(Mp3)),
        (b"\xFF\xFB\x90\0\0\0\0\0\0\0\0\0", Some(Mp3)),
        (b"\xFF\xF3\x44\0\0\0\0\0\0\0\0\0", Some(Mp3)),
        // What looks alike and isn't a sound: a picture in the same container, a film, a text in UTF-16, an AAC
        // stream, a text about tags, and files too short to tell.
        (b"RIFF\x24\0\0\0WEBP", None),
        (b"\0\0\0\x18ftypisom", None),
        (b"\xFF\xFEh\0i\0 \0t\0h\0", None),
        (b"\xFF\xF1\x50\x80\0\0\0\0\0\0\0\0", None),
        (b"ID3 tags are", None),
        (b"RIFF", None),
        (b"\xFF\xFB", None),
        (b"", None),
    ] {
        assert_eq!(AudioMediaType::from_header(header), expected, "{header:?}");
    }
    for (kind, name, format) in [
        (Wav, "audio/wav", "wav"),
        (Mp3, "audio/mpeg", "mp3"),
        (M4a, "audio/mp4", "m4a"),
        (Ogg, "audio/ogg", "ogg"),
        (Flac, "audio/flac", "flac"),
    ] {
        assert_eq!((kind.as_str(), kind.format()), (name, format));
    }
}

// TEST: PROTO-U-054
#[test]
fn proto_u_054_a_sounds_length_comes_from_its_own_headers() {
    use AudioMediaType::{Flac, M4a, Mp3, Ogg, Wav};
    let opus = [page(0, b"OpusHead\x01\x01"), page(48_000 * 9 + 1, b"x")].concat();
    let vorbis = [
        page(0, b"\x01vorbis\0\0\0\0\x01\x44\xAC\0\0"),
        page(44_100 * 7, b"x"),
    ]
    .concat();
    // Xing: a note in the first frame that counts the frames of a file with a changing bit rate.
    let counted = mp3(b"\0\0\0\0\0\0\0\0Xing\0\0\0\x01\0\0\x01\0", 500);
    let unfinished = wav(16_000, u32::MAX, 16_000 * 4);
    for (kind, bytes, seconds) in [
        (Wav, wav(16_000, 16_000 * 3, 16_000 * 3), 3),
        // Rounded up, and never 0.
        (Wav, wav(16_000, 16_001, 16_001), 2),
        (Wav, wav(16_000, 0, 0), 1),
        // A recorder that never wrote the length: what is there counts.
        (Wav, unfinished, 4),
        // A voice message as messaging apps save it: 9 s and one sample.
        (Ogg, opus, 10),
        (Ogg, vorbis, 7),
        (Mp3, mp3(&[], 16_000 * 5), 5),
        // 256 frames of 1152 samples at 44.1 kHz: 6.7 s.
        (Mp3, counted, 7),
        (Flac, flac(48_000, 48_000 * 11), 11),
        (M4a, m4a(1_000, 12_500), 13),
    ] {
        assert_eq!(kind.seconds(&bytes), seconds, "{kind:?}");
    }
    // Headers that say nothing: from the size, at a voice message's 2,000 bytes a second.
    for kind in [Wav, Mp3, M4a, Ogg, Flac] {
        assert_eq!(kind.seconds(&[0; 6_000]), 3, "{kind:?}");
        assert_eq!(kind.seconds(&[]), 1, "{kind:?}");
    }
}

// TEST: PROTO-U-054
/// Recorders that write as they go leave the length at 0, or at the highest number: that is no length, and never a
/// second. What is there counts, or a guess from the size, which never says that a sound is too long.
#[test]
fn proto_u_054_a_length_of_nothing_is_no_length() {
    use AudioMediaType::{Flac, M4a, Mp3, Ogg, Wav};
    let sized = |mut file: Vec<u8>, size: usize| {
        file.resize(size, 0);
        file
    };
    let opus = [page(0, b"OpusHead\x01\x01"), page(0, &vec![b'x'; 5_900])].concat();
    let uncounted = mp3(b"\0\0\0\0\0\0\0\0Xing\0\0\0\x01\0\0\0\0", 16_000 * 5);
    let long = 9 * 1024 * 1024;
    for (kind, bytes, seconds) in [
        (Wav, wav(16_000, 0, 16_000 * 40), 40),
        (Mp3, uncounted, 5),
        (Ogg, opus, 3),
        (M4a, sized(m4a(1_000, 0), 6_000), 3),
        (M4a, sized(m4a(1_000, u32::MAX), 6_000), 3),
        (Flac, sized(flac(48_000, 0), 6_000), 3),
        // Half a minute of FLAC, and ten minutes of a browser's recording.
        (Flac, sized(flac(48_000, 0), long / 3), MAX_SOUND_SECONDS),
        (M4a, sized(m4a(1_000, 0), long), MAX_SOUND_SECONDS),
    ] {
        assert_eq!(kind.seconds(&bytes), seconds, "{kind:?} {}", bytes.len());
    }
}

// TEST: PROTO-U-054
#[test]
fn proto_u_054_a_file_cut_or_damaged_anywhere_still_has_a_length() {
    let opus = [page(0, b"OpusHead\x01\x01"), page(48_000, b"x")].concat();
    for (kind, whole) in [
        (AudioMediaType::Wav, wav(16_000, 64, 64)),
        (AudioMediaType::Ogg, opus),
        (
            AudioMediaType::Mp3,
            mp3(b"\0\0\0\0Xing\0\0\0\x01\0\0\x01\0", 300),
        ),
        (AudioMediaType::Flac, flac(0, 5)),
        (AudioMediaType::M4a, m4a(0, 5)),
    ] {
        for end in 0..=whole.len() {
            assert!(kind.seconds(&whole[..end]) >= 1, "{kind:?} cut at {end}");
        }
        for at in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] = 0xFF;
            assert!(kind.seconds(&damaged) >= 1, "{kind:?} damaged at {at}");
        }
    }
}

fn route(hearing: Option<bool>) -> Value {
    let mut route = json!({
        "name":"local","protocol":"openai_responses","model":"example-model",
        "relay_path":"/relay/r/local","context_window":32_768,"max_output":4096,
        "native_tools":true,"parallel_tools":true,"vision":false,"reasoning":null
    });
    if let Some(hearing) = hearing {
        route["hearing"] = json!(hearing);
    }
    route
}

// TEST: PROTO-U-054
#[test]
fn proto_u_054_hearing_is_off_and_left_out_unless_set() -> TestResult {
    let mut schema = protocol_schema();
    schema["$ref"] = json!("#/definitions/ClientFrame");
    let validator = jsonschema::validator_for(&schema)?;
    for (sent, heard) in [(None, false), (Some(false), false), (Some(true), true)] {
        let wire = route(sent);
        assert!(validator.is_valid(&json!({"type":"session.update","route":wire})));
        let parsed: RouteSnapshot = serde_json::from_value(wire)?;
        assert_eq!(parsed.hearing, heard);
        // An older runtime refuses a field it doesn't know, so off is never written.
        assert_eq!(
            serde_json::to_value(&parsed)?,
            route(heard.then_some(true)),
            "{sent:?}"
        );
    }
    let row = PROTOCOL_REVISIONS
        .iter()
        .find(|revision| revision.number == 18)
        .ok_or("no row for revision 18")?;
    assert_eq!(row.schema, [("RouteSnapshot", "hearing")]);
    Ok(())
}

// TEST: PROTO-U-054
#[test]
fn proto_u_054_a_phones_recording_is_known_by_its_tracks() {
    let track = |kind: &[u8]| {
        [
            b"\0\0\0\x21hdlr\0\0\0\0\0\0\0\0".as_slice(),
            kind,
            b"\0\0\0\0",
        ]
        .concat()
    };
    let file = |brand: &[u8], tracks: &[&[u8]]| {
        let mut file = [b"\0\0\0\x18ftyp".as_slice(), brand, b"\0\0\0\0"].concat();
        for kind in tracks {
            file.extend(track(kind));
        }
        file
    };
    let sound = Some(AudioMediaType::M4a);
    for (tracks, expected) in [
        ([b"soun".as_slice()].as_slice(), sound),
        // A phone's recorder may keep a text track beside it; a film has a picture track, first or last.
        (&[b"soun", b"text"], sound),
        (&[b"vide", b"soun"], None),
        (&[b"soun", b"vide"], None),
        (&[b"text"], None),
        (&[], None),
    ] {
        for brand in [b"mp42".as_slice(), b"isom", b"3gp4"] {
            let file = file(brand, tracks);
            assert_eq!(AudioMediaType::from_header(&file), None);
            assert_eq!(AudioMediaType::from_tracks(&file), expected, "{tracks:?}");
        }
    }
    // Not an MPEG-4 file at all, and one cut inside a track's box.
    assert_eq!(AudioMediaType::from_tracks(&track(b"soun")), None);
    let whole = file(b"mp42", &[b"soun"]);
    assert_eq!(AudioMediaType::from_tracks(&whole[..whole.len() - 6]), None);
}
