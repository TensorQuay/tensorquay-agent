//! Confined, bounded reads of sound files (TOOL-U-174): one attached to a message, or one the agent read.
use crate::{ImageError, WorkspaceRoot, image};
use tqa_types::{AUDIO_HEADER_BYTES, AudioMediaType, MAX_SOUND_BYTES, MAX_SOUND_SECONDS};

/// A readable sound file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SoundData {
    /// The format recognised from the bytes.
    pub media_type: AudioMediaType,
    /// The whole file, at most [`MAX_SOUND_BYTES`].
    pub bytes: Vec<u8>,
    /// How long it plays, at most [`MAX_SOUND_SECONDS`].
    pub seconds: u32,
}

/// Why a file isn't sent as sound. Errors carry no path or file content.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SoundError {
    /// The file is readable but is not a supported sound format.
    #[error("not a sound")]
    NotSound,
    /// The file is larger than [`MAX_SOUND_BYTES`].
    #[error("too large")]
    TooLarge,
    /// The sound is longer than [`MAX_SOUND_SECONDS`].
    #[error("too long")]
    TooLong,
    /// The path climbs, is absolute or names a link, or the file is missing or not a regular one.
    #[error("unreadable")]
    Unreadable,
}

/// Reads a sound anywhere in the workspace, `path` relative to its root, confined as [`crate::read_workspace_image`]
/// is: no link leads out.
///
/// # Errors
/// `Unreadable`, `NotSound`, `TooLarge` or `TooLong`, checked in that order; a file that grows while it is read is
/// also `TooLarge`.
pub fn read_workspace_sound(
    workspace: &WorkspaceRoot,
    path: &str,
) -> Result<SoundData, SoundError> {
    let mut file = image::open_workspace_file(workspace, path).map_err(unread)?;
    let header = image::header(&mut file, AUDIO_HEADER_BYTES).map_err(unread)?;
    let known = AudioMediaType::from_header(&header);
    if known.is_none() && !general_mpeg4(&header) {
        return Err(SoundError::NotSound);
    }
    let size = file.metadata().map_err(|_| SoundError::Unreadable)?.len();
    if size > MAX_SOUND_BYTES as u64 {
        // A large MPEG-4 file without a sound's brand is most likely a film; it isn't read to find out.
        return Err(known.map_or(SoundError::NotSound, |_| SoundError::TooLarge));
    }
    let bytes = image::read_bounded(&mut file, MAX_SOUND_BYTES).map_err(unread)?;
    let media_type = known
        .or_else(|| AudioMediaType::from_tracks(&bytes))
        .ok_or(SoundError::NotSound)?;
    let seconds = media_type.seconds(&bytes);
    if seconds > MAX_SOUND_SECONDS {
        return Err(SoundError::TooLong);
    }
    Ok(SoundData {
        media_type,
        bytes,
        seconds,
    })
}

/// Whether `header` starts an MPEG-4 file, whose tracks say what it is ([`AudioMediaType::from_tracks`]).
pub(crate) fn general_mpeg4(header: &[u8]) -> bool {
    header.get(4..8) == Some(b"ftyp".as_slice())
}

/// The endings sounds are saved under, those of formats no model is sent included. A film's `mp4` isn't one.
const SOUND_NAMES: [&str; 14] = [
    "wav", "mp3", "m4a", "m4b", "ogg", "oga", "opus", "flac", "aac", "amr", "aif", "aiff", "caf",
    "wma",
];

/// Whether a file's name says that it is a sound. What it is, its bytes alone decide; the name only says whether a file
/// that isn't recognised needs a word about it.
#[must_use]
pub fn named_as_sound(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ending| {
            SOUND_NAMES
                .iter()
                .any(|name| ending.eq_ignore_ascii_case(name))
        })
}

const fn unread(error: ImageError) -> SoundError {
    match error {
        ImageError::TooLarge => SoundError::TooLarge,
        _ => SoundError::Unreadable,
    }
}

/// The first words of a sound's `read_file` summary: the runner finds the result by them and, on a route that hears,
/// sends the file to the model beside it (CORE-U-101).
pub const SOUND_SUMMARY: &str = "[sound file, ";
/// What stands before the seconds in the summary.
const PLAYS: &str = " bytes, plays ";

/// A sound's kind, size and length; no length for a file too large to be sent.
pub(crate) fn summary(kind: AudioMediaType, size: u64, seconds: Option<u32>) -> String {
    let plays = seconds.map_or_else(
        || " bytes".to_owned(),
        |seconds| format!("{PLAYS}{seconds} s"),
    );
    format!(
        "{SOUND_SUMMARY}{}, {size}{plays}: goes to you as sound when this model hears]",
        kind.as_str()
    )
}

/// The summary of a file that is only named as a sound.
pub(crate) fn unrecognised(size: u64) -> String {
    format!(
        "[unrecognised sound file, {size} bytes: damaged, or in a format that isn't sent as sound. Convert it to WAV or \
         MP3 in the workspace (with a tool you can install or write), then read the new file]"
    )
}

/// The seconds a `read_file` result names for the sound it is about; `None` for any other result, or for a sound that
/// is too large or too long to be sent.
#[must_use]
pub fn sound_seconds(result: &str) -> Option<u32> {
    let (_, rest) = result.strip_prefix(SOUND_SUMMARY)?.split_once(PLAYS)?;
    let (seconds, _) = rest.split_once(" s:")?;
    seconds
        .parse()
        .ok()
        .filter(|seconds| *seconds <= MAX_SOUND_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::named_as_sound;

    // TEST: TOOL-U-174
    #[test]
    fn tool_u_174_a_name_says_sound_by_its_ending() {
        for (path, sound) in [
            ("uploads/a.ogg", true),
            ("uploads/PTT-0001.OPUS", true),
            ("memo.amr", true),
            ("film.mp4", false),
            ("notes.txt", false),
            ("uploads/ogg", false),
        ] {
            assert_eq!(named_as_sound(path), sound, "{path}");
        }
    }
}
