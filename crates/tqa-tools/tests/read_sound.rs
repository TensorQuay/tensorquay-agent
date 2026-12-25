//! TOOL-U-174: `read_file` on a sound says what it is and how long it plays, by its bytes and not its name, so the
//! runner can give it to a model that hears (CORE-U-101). Found on 25 Dec 2026: an agent asked about a voice message
//! read `[binary file, N bytes]` and told the person it couldn't hear it.
#[path = "support/context.rs"]
mod support;
use serde_json::json;
use std::{error::Error, fs, os::unix::fs::symlink};
use tqa_testkit::workspace_fixture;
use tqa_tools::{
    SOUND_SUMMARY, SoundError, Tool, WorkspaceRoot, builtin::ReadFile, read_workspace_sound,
    sound_seconds,
};
use tqa_types::{AudioMediaType, MAX_SOUND_BYTES, MAX_SOUND_SECONDS};
type TestResult = Result<(), Box<dyn Error>>;

/// A voice message as messaging apps save it: Opus in Ogg, `seconds` long.
fn voice(seconds: u32) -> Vec<u8> {
    let page = |position: u64, body: &[u8]| {
        let mut page = b"OggS\0\0".to_vec();
        page.extend(position.to_le_bytes());
        page.extend([0; 13]);
        page.extend(body);
        page
    };
    [
        page(0, b"OpusHead\x01\x01"),
        page(u64::from(seconds) * 48_000, b"voice"),
    ]
    .concat()
}

// TEST: TOOL-U-174
#[tokio::test]
async fn tool_u_174_a_sound_reads_as_a_sound_with_its_length() -> TestResult {
    let fixture = workspace_fixture()?;
    let cx = support::context(&fixture);
    fs::create_dir_all(fixture.root().join("uploads"))?;
    fs::write(fixture.root().join("uploads/voice.ogg"), voice(14))?;
    fs::write(fixture.root().join("note.data"), voice(3))?;
    let mut large = voice(3);
    large.resize(MAX_SOUND_BYTES + 1, 0);
    fs::write(fixture.root().join("large.ogg"), large)?;
    let read = async |path: &str| {
        ReadFile::new()
            .call(json!({ "path": path }), &cx)
            .await
            .map(|output| output.text)
    };
    let size = voice(14).len();
    let sound = read("uploads/voice.ogg").await?;
    assert_eq!(
        sound,
        format!(
            "[sound file, audio/ogg, {size} bytes, plays 14 s: goes to you as sound when this model hears]"
        )
    );
    assert!(sound.starts_with(SOUND_SUMMARY));
    assert_eq!(sound_seconds(&sound), Some(14));
    // By its bytes, whatever its name.
    assert_eq!(sound_seconds(&read("note.data").await?), Some(3));
    // A phone's recording that calls itself a general MPEG-4 file, and a film.
    let mpeg4 = |tracks: &[&[u8]]| {
        let mut file = b"\0\0\0\x18ftypmp42\0\0\0\0".to_vec();
        for kind in tracks {
            file.extend(b"\0\0\0\x21hdlr\0\0\0\0\0\0\0\0");
            file.extend(*kind);
        }
        file
    };
    fs::write(fixture.root().join("memo.m4a"), mpeg4(&[b"soun"]))?;
    fs::write(fixture.root().join("film.mp4"), mpeg4(&[b"vide", b"soun"]))?;
    assert!(read("memo.m4a").await?.contains("audio/mp4"));
    assert!(read("film.mp4").await?.starts_with("[binary file"));
    // Named as a sound, but another format inside: the way to hear it, never just a binary file.
    let other = b"#!AMR\n\x3c\0\0\0";
    fs::write(fixture.root().join("memo.AMR"), other)?;
    fs::write(fixture.root().join("memo.bin"), other)?;
    let named = read("memo.AMR").await?;
    assert_eq!(
        named,
        "[unrecognised sound file, 10 bytes: damaged, or in a format that isn't sent as sound. Convert it to WAV or MP3 \
         in the workspace (with a tool you can install or write), then read the new file]"
    );
    assert_eq!(sound_seconds(&named), None);
    assert_eq!(read("memo.bin").await?, "[binary file, 10 bytes]");
    for name in ["voice.weba", "voice.mka", "voice.mpga"] {
        fs::write(fixture.root().join(name), other)?;
        assert!(
            read(name).await?.starts_with("[unrecognised sound"),
            "{name}"
        );
    }
    // A long recording that calls itself a general MPEG-4 file is too large, not damaged; a film stays a file.
    let mut long = mpeg4(&[b"soun"]);
    long.resize(MAX_SOUND_BYTES + 1, 0);
    fs::write(fixture.root().join("long.m4a"), &long)?;
    fs::write(fixture.root().join("long.mp4"), &long)?;
    let said = read("long.m4a").await?;
    assert!(said.starts_with("[sound file, audio/mp4, "), "{said}");
    assert_eq!(sound_seconds(&said), None);
    assert!(read("long.mp4").await?.starts_with("[binary file"));
    // Too large to be sent: still a sound, without a length.
    let large = read("large.ogg").await?;
    assert!(large.starts_with(SOUND_SUMMARY), "{large}");
    assert_eq!(sound_seconds(&large), None);
    assert_eq!(sound_seconds("[binary file, 6 bytes]"), None);
    Ok(())
}

// TEST: TOOL-U-174
#[test]
fn tool_u_174_a_sound_is_read_whole_within_its_bounds_and_nothing_leads_out() -> TestResult {
    let workspace = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir_all(root.join("uploads"))?;
    fs::write(root.join("uploads/voice.ogg"), voice(14))?;
    fs::write(root.join("notes.txt"), "plain words")?;
    fs::write(
        root.join("film.mp4"),
        b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2",
    )?;
    fs::write(root.join("longest.ogg"), voice(MAX_SOUND_SECONDS))?;
    fs::write(root.join("long.ogg"), voice(MAX_SOUND_SECONDS + 1))?;
    let mut large = voice(3);
    large.resize(MAX_SOUND_BYTES + 1, 0);
    fs::write(root.join("large.ogg"), large)?;
    let mut recording = b"\0\0\0\x18ftypmp42\0\0\0\0".to_vec();
    recording.resize(MAX_SOUND_BYTES + 1, 0);
    fs::write(root.join("memo.m4a"), &recording)?;
    fs::write(root.join("holiday.mp4"), &recording)?;
    fs::write(outside.path().join("other.ogg"), voice(5))?;
    symlink(outside.path(), root.join("out"))?;
    symlink(outside.path().join("other.ogg"), root.join("link.ogg"))?;
    let root = WorkspaceRoot::open(root).map_err(|error| error.to_string())?;
    let sound = read_workspace_sound(&root, "uploads/voice.ogg")?;
    assert_eq!((sound.media_type, sound.seconds), (AudioMediaType::Ogg, 14));
    assert_eq!(sound.bytes, voice(14));
    assert_eq!(
        read_workspace_sound(&root, "longest.ogg").map(|sound| sound.seconds),
        Ok(MAX_SOUND_SECONDS)
    );
    for (path, expected) in [
        ("notes.txt", SoundError::NotSound),
        ("film.mp4", SoundError::NotSound),
        ("long.ogg", SoundError::TooLong),
        ("large.ogg", SoundError::TooLarge),
        ("memo.m4a", SoundError::TooLarge),
        ("holiday.mp4", SoundError::NotSound),
        ("missing.ogg", SoundError::Unreadable),
        ("uploads", SoundError::Unreadable),
        ("link.ogg", SoundError::Unreadable),
        ("out/other.ogg", SoundError::Unreadable),
        ("../other.ogg", SoundError::Unreadable),
        ("/etc/hostname", SoundError::Unreadable),
    ] {
        assert_eq!(read_workspace_sound(&root, path), Err(expected), "{path}");
    }
    Ok(())
}
