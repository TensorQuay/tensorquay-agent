//! Sound files in the model's request (CORE-U-101): those attached to the run's own message, and the latest
//! [`SENT_SOUNDS`] the agent read with `read_file` (TOOL-U-174), each beside its message or result, on a route that
//! hears, within the window and the route's request budget. A sound that isn't sent gets one line that says why and what
//! to do about it, so the model never says it can't hear a message it was given, or thinks it was given one it wasn't.
//! The journal keeps the path only; the bytes are read again for each request and never journaled or logged.
use tqa_llm::{CompletionRequest, ContentPart, Role};
use tqa_tools::{SOUND_SUMMARY, SoundData, SoundError, read_workspace_sound, sound_seconds};
use tqa_types::{MAX_SOUNDS_PER_MESSAGE, SOUND_TOKENS_PER_SECOND, ServerFrame};

use super::held_media::paths_read;
use crate::runner::session::{Execution, Stop};

/// How many of the run's latest sounds read with `read_file` go to the model.
pub(crate) const SENT_SOUNDS: usize = 3;

/// The built-in tool whose results name a sound.
const READ_FILE: &str = "read_file";

/// The endings of the formats [`tqa_types::AudioMediaType`] recognises.
const SOUND_NAMES: [&str; 9] = [
    "wav", "mp3", "m4a", "m4b", "mp4", "ogg", "oga", "opus", "flac",
];

/// Why a sound isn't sent; the fixed words the model reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Reason {
    NotSetToHear,
    NoSoundHere,
    Format,
    TooLarge,
    TooLong,
    Unreadable,
    LimitReached,
    Earlier,
    NoRoom,
    LeftOut,
}

impl Reason {
    const fn as_str(self) -> &'static str {
        match self {
            Self::NotSetToHear => {
                "this model isn't set to hear, so you don't hear it. Tell the person so in one sentence: an \
                 administrator can switch on \"This model can hear\" in Settings > Models if it does, or the person can \
                 choose a model that hears"
            }
            Self::NoSoundHere => {
                "this model's server takes no sound, so you don't hear it. Tell the person so in one sentence: they can \
                 choose a model that hears"
            }
            Self::Format => {
                "this model's server doesn't take this sound format: convert the file to WAV or MP3 in the workspace \
                 (with a tool you can install or write), then read the new file with read_file to hear it"
            }
            Self::TooLarge => {
                "too large to be sent: make a smaller or shorter copy in the workspace, then read that with read_file"
            }
            Self::TooLong => {
                "over 20 minutes, too long to be sent: cut it into parts in the workspace, then read them one by one \
                 with read_file"
            }
            Self::Unreadable => "unreadable",
            Self::LimitReached => {
                "too many sounds in one message: read it with read_file to hear it"
            }
            Self::LeftOut => super::held_media::LEFT_OUT,
            Self::Earlier => "no longer sent: read it again with read_file to hear it",
            Self::NoRoom => {
                "no room for it in this request: make a shorter copy in the workspace, then read that with read_file"
            }
        }
    }
}

/// One sound of the request: where it belongs, and its data or why it isn't sent.
struct Sound {
    /// The message it belongs to: the person's, or the `read_file` result.
    index: usize,
    /// Attached to the person's message; else read by the agent.
    attached: bool,
    path: String,
    data: Result<SoundData, Reason>,
}

impl Execution<'_> {
    /// `request` with its sounds, and the window tokens they take. `current` is the person's message and its
    /// attachments, `used` the window's estimated input tokens so far and `capacity` its input room.
    pub(super) async fn attach_sounds(
        &self,
        request: CompletionRequest,
        current: Option<(usize, Vec<String>)>,
        used: u64,
        capacity: u32,
    ) -> Result<(CompletionRequest, u64), Stop> {
        let mut sounds = self.attached_sounds(current).await?;
        sounds.extend(self.read_sounds(&request).await?);
        let left_out = self.results_left_out(&request);
        for sound in &mut sounds {
            let failed = if sound.attached {
                self.message_left_out()
            } else {
                left_out.contains(&sound.index)
            };
            if failed && sound.data.is_ok() {
                sound.data = Err(Reason::LeftOut);
            }
        }
        if sounds.is_empty() {
            return Ok((request, 0));
        }
        let budget = usize::try_from(self.route().request_budget()).unwrap_or(usize::MAX);
        // What is in the request was allowed by the route's snapshot; the length doesn't depend on it.
        let mut route = self.provider().route().clone();
        route.vision = true;
        route.hearing = true;
        loop {
            let rendered = render(&request, &sounds);
            let tokens = tokens_of(&sounds);
            let fits = tokens <= self.sound_room()
                && used.saturating_add(tokens) <= u64::from(capacity)
                && tqa_llm::request_body_len(&route, &rendered)
                    .is_ok_and(|length| length <= budget);
            if fits || !drop_one(&mut sounds) {
                return Ok((rendered, tokens));
            }
        }
    }

    /// The sounds among the attachments of the person's message, in order.
    async fn attached_sounds(
        &self,
        current: Option<(usize, Vec<String>)>,
    ) -> Result<Vec<Sound>, Stop> {
        let Some((index, attachments)) = current else {
            return Ok(Vec::new());
        };
        let mut sounds: Vec<Sound> = Vec::new();
        for path in attachments {
            // Most routes don't hear: there only a file named as a sound is opened, to say why it isn't sent.
            if self.deaf().is_some() && !named_as_sound(&path) {
                continue;
            }
            let data = match self.read_sound(&path).await? {
                // Any other attachment is a path in the message's text, as ever.
                Err(SoundError::NotSound | SoundError::Unreadable) => continue,
                read => self.sendable(read),
            };
            let sent = sounds.iter().filter(|sound| sound.data.is_ok()).count();
            let data = if sent == MAX_SOUNDS_PER_MESSAGE {
                data.and(Err(Reason::LimitReached))
            } else {
                data
            };
            sounds.push(Sound {
                index,
                attached: true,
                path,
                data,
            });
        }
        Ok(sounds)
    }

    /// The sounds the agent read, in order: the latest [`SENT_SOUNDS`] with their data.
    async fn read_sounds(&self, request: &CompletionRequest) -> Result<Vec<Sound>, Stop> {
        let results = sound_results(request, self.runner.names.to_model(READ_FILE));
        let earlier = results.len().saturating_sub(SENT_SOUNDS);
        let mut sounds = Vec::with_capacity(results.len());
        for (position, (index, path)) in results.into_iter().enumerate() {
            let data = match self.deaf() {
                Some(reason) => Err(reason),
                None if position < earlier => Err(Reason::Earlier),
                None => self.sendable(self.read_sound(&path).await?),
            };
            sounds.push(Sound {
                index,
                attached: false,
                path,
                data,
            });
        }
        Ok(sounds)
    }

    /// Why this route hears nothing at all, or `None` when it hears.
    fn deaf(&self) -> Option<Reason> {
        if !self.provider().route().protocol.has_sound() {
            Some(Reason::NoSoundHere)
        } else if self.route().hearing {
            None
        } else {
            Some(Reason::NotSetToHear)
        }
    }

    /// A sound as read, or why it can't go to this route's model.
    fn sendable(&self, read: Result<SoundData, SoundError>) -> Result<SoundData, Reason> {
        if let Some(reason) = self.deaf() {
            return Err(reason);
        }
        let sound = read.map_err(|error| match error {
            SoundError::TooLarge => Reason::TooLarge,
            SoundError::TooLong => Reason::TooLong,
            SoundError::NotSound | SoundError::Unreadable => Reason::Unreadable,
        })?;
        if self
            .provider()
            .route()
            .protocol
            .takes_sound(sound.media_type)
        {
            Ok(sound)
        } else {
            Err(Reason::Format)
        }
    }

    /// One confined read of a sound off the async runtime, under the run's cancel and deadline.
    async fn read_sound(&self, path: &str) -> Result<Result<SoundData, SoundError>, Stop> {
        let (workspace, path) = (self.runner.workspace.clone(), relative(path));
        let task = tokio::task::spawn_blocking(move || read_workspace_sound(&workspace, &path));
        Ok(self
            .watch()
            .wait(task)
            .await?
            .unwrap_or(Err(SoundError::Unreadable)))
    }

    /// The window tokens a request's sounds may take together: half the route's window. So a long sound is left out with
    /// its reason, and never makes a run fold its history again and again for room it can't make.
    fn sound_room(&self) -> u64 {
        let window = self.route().context_window;
        u64::from(window.unwrap_or(crate::limits::DEFAULT_CONTEXT_WINDOW)) / 2
    }

    /// The window tokens of the sounds attached to the message current at `frames`, as a request built then sent them.
    pub(super) async fn attached_sound_tokens(&self, frames: &[ServerFrame]) -> Result<u64, Stop> {
        if self.deaf().is_some() {
            return Ok(0);
        }
        let turn = tqa_context::project_turn(frames)?;
        if turn.current_user.is_none() {
            return Ok(0);
        }
        let mut sounds = self.attached_sounds(Some((0, turn.attachments))).await?;
        while tokens_of(&sounds) > self.sound_room() && drop_one(&mut sounds) {}
        Ok(tokens_of(&sounds))
    }

    /// The window tokens the next request's read sounds take beside the attached ones, for the compaction trigger.
    pub(in crate::runner) async fn read_sound_tokens(&self) -> Result<u64, Stop> {
        if self.deaf().is_some() {
            return Ok(0);
        }
        let attached = self.attached_sound_tokens(&self.frames).await?;
        let projected = tqa_context::project(&self.frames)?;
        let read = projected
            .iter()
            .rev()
            .filter(|message| message.role == tqa_context::Role::Tool)
            .filter(|message| message.text.starts_with(SOUND_SUMMARY))
            .take(SENT_SOUNDS)
            .filter_map(|message| sound_seconds(&message.text))
            .fold(0_u64, |sum, seconds| sum.saturating_add(tokens(seconds)));
        Ok(read.min(self.sound_room().saturating_sub(attached)))
    }
}

fn tokens(seconds: u32) -> u64 {
    u64::from(seconds) * u64::from(SOUND_TOKENS_PER_SECOND)
}

fn tokens_of(sounds: &[Sound]) -> u64 {
    sounds
        .iter()
        .filter_map(|sound| sound.data.as_ref().ok())
        .fold(0, |sum, sound| sum.saturating_add(tokens(sound.seconds)))
}

/// Leaves out one more sound, the one missed least: the oldest the agent read, which it can read again, then the last
/// of the person's; false when none is left.
fn drop_one(sounds: &mut [Sound]) -> bool {
    let sent = |sound: &&mut Sound| sound.data.is_ok();
    let next = if sounds
        .iter()
        .any(|sound| !sound.attached && sound.data.is_ok())
    {
        sounds.iter_mut().filter(|sound| !sound.attached).find(sent)
    } else {
        sounds.iter_mut().rev().find(sent)
    };
    let Some(sound) = next else {
        return false;
    };
    sound.data = Err(Reason::NoRoom);
    true
}

/// Whether a file's name says that it is a sound. The content decides that, always; the name only says whether a route
/// that doesn't hear needs to look.
fn named_as_sound(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| {
            SOUND_NAMES
                .iter()
                .any(|name| extension.eq_ignore_ascii_case(name))
        })
}

/// A path as the workspace reader takes it: relative to the root, the sandbox's `/workspace/` prefix off.
fn relative(path: &str) -> String {
    path.strip_prefix("/workspace/")
        .unwrap_or(path)
        .trim_start_matches("./")
        .to_owned()
}

/// The tool results that answer a `read_file` of a sound, in order: (message index, the path read).
fn sound_results(request: &CompletionRequest, name: &str) -> Vec<(usize, String)> {
    let paths = paths_read(request, name);
    request
        .messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == Role::Tool)
        .filter(|(_, message)| {
            message.content.iter().any(
                |part| matches!(part, ContentPart::Text(text) if text.starts_with(SOUND_SUMMARY)),
            )
        })
        .filter_map(|(index, _)| Some((index, paths.get(&index)?.clone())))
        .collect()
}

/// The request with each sound beside its message, or the line that says why it isn't there.
fn render(request: &CompletionRequest, sounds: &[Sound]) -> CompletionRequest {
    let mut rendered = request.clone();
    for sound in sounds {
        let Some(message) = rendered.messages.get_mut(sound.index) else {
            continue;
        };
        match &sound.data {
            Ok(data) => message.content.push(ContentPart::Audio {
                media_type: data.media_type,
                data: data.bytes.clone(),
            }),
            Err(reason) => {
                let line = if sound.attached {
                    // The path is the person's file name: quoted, as data.
                    let path = serde_json::to_string(&format!("/workspace/{}", sound.path))
                        .unwrap_or_else(|_| "\"\"".into());
                    format!("\n[Sound not sent, data only: {path}: {}]", reason.as_str())
                } else {
                    format!("\n[Sound not sent: {}]", reason.as_str())
                };
                if let Some(ContentPart::Text(text)) = message
                    .content
                    .iter_mut()
                    .find(|part| matches!(part, ContentPart::Text(_)))
                {
                    text.push_str(&line);
                }
            }
        }
    }
    rendered
}

#[cfg(test)]
mod tests {
    use super::{named_as_sound, relative};

    // TEST: CORE-U-101
    #[test]
    fn core_u_101_a_path_is_read_as_the_agent_writes_it() {
        for written in [
            "uploads/a.ogg",
            "./uploads/a.ogg",
            "/workspace/uploads/a.ogg",
        ] {
            assert_eq!(relative(written), "uploads/a.ogg", "{written}");
        }
        for (path, sound) in [
            ("uploads/a.ogg", true),
            ("uploads/PTT-0001.OPUS", true),
            ("uploads/notes.txt", false),
            ("uploads/ogg", false),
        ] {
            assert_eq!(named_as_sound(path), sound, "{path}");
        }
    }
}
