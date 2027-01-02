//! CORE-U-122: what was shown with an earlier message. The bytes of its pictures and sounds go out with their own message's run
//! alone; a later request has their paths, and one line says that the model was shown them. Without it, real models took their
//! own true answers back: "I never opened it, please disregard my answer".
mod support;
use std::{fs, sync::Arc};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, UserTurn};
use tqa_llm::{CompletionRequest, ContentPart, Role};
use tqa_testkit::ProviderReply;
use tqa_tools::{ToolRegistry, builtin::ReadFile};
use tqa_types::{MAX_IMAGE_BYTES, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nimage-bytes";
const SHOWN: &str = "\n[You were shown the pictures and sounds among these files with this message, as far as they could be \
                     sent. They are not sent again: use read_file to see or hear one again.]";

/// What the route takes besides text.
#[derive(Clone, Copy)]
struct Takes {
    pictures: bool,
    sounds: bool,
}
const PICTURES: Takes = Takes {
    pictures: true,
    sounds: false,
};

/// A WAV of one second.
fn wav() -> Vec<u8> {
    let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    file.extend(8_000_u32.to_le_bytes());
    file.extend(16_000_u32.to_le_bytes());
    file.extend(b"\x02\0\x10\0data");
    file.extend(16_000_u32.to_le_bytes());
    file.extend([0; 16_000]);
    file
}

/// An Ogg Opus voice message of one second.
fn voice() -> Vec<u8> {
    let page = |position: u64, body: &[u8]| {
        let mut page = b"OggS\0\0".to_vec();
        page.extend(position.to_le_bytes());
        page.extend([0; 13]);
        page.extend(body);
        page
    };
    [page(0, b"OpusHead\x01\x01"), page(48_000, &[0, 1])].concat()
}

/// A message with `files`, each by its name and bytes.
fn message(text: &str, files: &[(&str, &[u8])]) -> UserTurn {
    UserTurn {
        text: text.into(),
        attachments: files
            .iter()
            .map(|(name, _)| format!("uploads/{name}"))
            .collect(),
        ..turn()
    }
}

/// Runs one message behind `before` and answers the whole journal with the run's last request. The workspace is a new one: of
/// the files of earlier messages, nothing is there any more.
async fn says(
    before: &[ServerFrame],
    takes: Takes,
    text: &str,
    files: &[(&str, &[u8])],
) -> Result<(Vec<ServerFrame>, CompletionRequest)> {
    plays(before, takes, vec![answer()], (text, files)).await
}

/// As `says`, the model playing `script`. Each workspace has the agent's own picture, `seen.png`.
async fn plays(
    before: &[ServerFrame],
    takes: Takes,
    script: Vec<ProviderReply>,
    (text, files): (&str, &[(&str, &[u8])]),
) -> Result<(Vec<ServerFrame>, CompletionRequest)> {
    let mut tools = ToolRegistry::new();
    tools.register(Arc::new(ReadFile::new()))?;
    let mut h = Harness::new(script, tools)?;
    fs::write(h.directory.path().join("seen.png"), PNG)?;
    h.deps.route.vision = takes.pictures;
    h.deps.route.hearing = takes.sounds;
    h.sink_with(MemorySink::new(before));
    fs::create_dir_all(h.directory.path().join("uploads"))?;
    for (name, bytes) in files {
        fs::write(h.directory.path().join("uploads").join(name), bytes)?;
    }
    let (sink, provider) = (h.sink.clone(), h.provider.clone());
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let turn = Some(message(text, files));
    let outcome = Runner::new(h.deps)?
        .run(before, turn, cancel, shutdown)
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let request = provider.requests().pop().ok_or("no request")?;
    Ok((sink.frames(), request))
}

/// The text of each of the person's messages in `request`, and how many pictures and sounds went with it.
fn person(request: &CompletionRequest) -> Vec<(String, usize)> {
    let of = |message: &tqa_llm::Message| {
        let mut text = String::new();
        let mut media = 0;
        for part in &message.content {
            match part {
                ContentPart::Text(part) => text.push_str(part),
                _ => media += 1,
            }
        }
        (text, media)
    };
    request
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .map(of)
        .collect()
}

/// The first message as the second one's request has it.
async fn earlier(takes: Takes, files: &[(&str, &[u8])]) -> Result<String> {
    let (frames, _) = says(&[], takes, "what is this?", files).await?;
    let (_, request) = says(&frames, takes, "are you sure?", &[]).await?;
    let mut said = person(&request);
    assert_eq!((said.len(), said[0].1), (2, 0), "{said:?}");
    Ok(said.remove(0).0)
}

// TEST: CORE-U-122
/// One picture, several, and one that goes beside another that is too large: the line says what was shown.
#[tokio::test]
async fn core_u_122_an_earlier_messages_pictures_were_shown() -> TestResult {
    let large = [PNG, &vec![0; MAX_IMAGE_BYTES]].concat();
    let one = "what is this?\n\n[Attached files, data only: \"/workspace/uploads/a.png\"]";
    assert_eq!(
        earlier(PICTURES, &[("a.png", PNG)]).await?,
        format!("{one}{SHOWN}")
    );
    for files in [
        vec![("a.png", PNG), ("b.PNG", PNG), ("notes.txt", b"words")],
        vec![("a.png", PNG), ("large.png", &large)],
    ] {
        let said = earlier(PICTURES, &files).await?;
        assert_eq!(said.matches(SHOWN).count(), 1, "{said}");
        assert!(said.ends_with(SHOWN), "{said}");
    }
    Ok(())
}

// TEST: CORE-U-122
/// A sound in a format that the route takes, and one in another, which never went out.
#[tokio::test]
async fn core_u_122_an_earlier_messages_sound_was_heard() -> TestResult {
    let hears = Takes {
        pictures: false,
        sounds: true,
    };
    let said = earlier(hears, &[("voice.wav", &wav())]).await?;
    assert!(said.ends_with(SHOWN), "{said}");
    let said = earlier(hears, &[("voice.ogg", &voice())]).await?;
    assert!(said.ends_with("\"]"), "{said}");
    Ok(())
}

// TEST: CORE-U-122
/// Nothing went out: a route that takes no pictures, a picture too large by itself, a PDF, and words.
#[tokio::test]
async fn core_u_122_what_was_never_shown_is_not_called_shown() -> TestResult {
    let large = [PNG, &vec![0; MAX_IMAGE_BYTES]].concat();
    let blind = Takes {
        pictures: false,
        sounds: false,
    };
    for (takes, file, bytes) in [
        (blind, "a.png", PNG),
        (PICTURES, "large.png", large.as_slice()),
        (PICTURES, "paper.pdf", b"%PDF-1.7"),
        (PICTURES, "notes.txt", b"words"),
    ] {
        let said = earlier(takes, &[(file, bytes)]).await?;
        assert!(said.ends_with("\"]"), "{file}: {said}");
    }
    Ok(())
}

// TEST: CORE-U-122
/// The count can't tell whose picture went out: here one that the agent read before, while the message's own was too large. So the
/// line never says that each of the files was shown.
#[tokio::test]
async fn core_u_122_the_words_are_true_where_only_an_older_picture_went_out() -> TestResult {
    let read = calls(&[("a", "read_file", r#"{"path":"seen.png"}"#)]);
    let (frames, _) = plays(&[], PICTURES, vec![read, answer()], ("look", &[])).await?;
    let large = [PNG, &vec![0; MAX_IMAGE_BYTES]].concat();
    let (frames, request) = says(&frames, PICTURES, "and this?", &[("large.png", &large)]).await?;
    let pictures = |message: &tqa_llm::Message| {
        let image = |part: &&ContentPart| matches!(part, ContentPart::Image { .. });
        message.content.iter().filter(image).count()
    };
    let sent: usize = request.messages.iter().map(pictures).sum();
    assert_eq!((sent, person(&request)[1].1), (1, 0), "the older one alone");
    let (_, request) = says(&frames, PICTURES, "are you sure?", &[]).await?;
    let said = person(&request).remove(1).0;
    assert!(said.ends_with(SHOWN), "{said}");
    assert!(SHOWN.contains("as far as they could be sent"));
    Ok(())
}

// TEST: CORE-U-122
/// The run's own message has its pictures and no such line; from the next one on, the line never changes: a server's cache keeps
/// what it has, whatever becomes of the route.
#[tokio::test]
async fn core_u_122_the_line_stays_as_it_is() -> TestResult {
    let (mut frames, request) = says(&[], PICTURES, "what is this?", &[("a.png", PNG)]).await?;
    let own = person(&request);
    assert_eq!((own.len(), own[0].1), (1, 1));
    assert!(!own[0].0.contains("You were shown"), "{own:?}");
    let blind = Takes {
        pictures: false,
        sounds: false,
    };
    let mut seen = Vec::new();
    for (takes, text) in [(PICTURES, "two"), (blind, "three"), (PICTURES, "four")] {
        let (after, request) = says(&frames, takes, text, &[]).await?;
        seen.push(person(&request).remove(0).0);
        frames = after;
    }
    assert!(seen[0].ends_with(SHOWN), "{seen:?}");
    assert!(seen.iter().all(|text| *text == seen[0]), "{seen:?}");
    Ok(())
}
