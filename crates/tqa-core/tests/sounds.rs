//! CORE-U-101: sound files in the model's request. One attached to the person's message, or read by the agent
//! (TOOL-U-174), goes to a model that hears; anywhere else one line says why not and what to do, so the agent never says
//! it can't hear a message it was given, and never thinks it was given one it wasn't. Found on 25 Dec 2026: a person's
//! voice message reached the task and the model never got it.
mod support;
use serde_json::Value;
use std::{error::Error, fs, sync::Arc};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RouteProvider, RunOutcome, Runner, UserTurn};
use tqa_llm::{
    CompletionRequest, ContentPart, FinishReason, LlmError, Registry, Role, StreamChunk,
};
use tqa_testkit::{FakeProvider, ProviderReply};
use tqa_tools::{ToolRegistry, builtin::ReadFile};
use tqa_types::{AudioMediaType, Event, ServerFrame, WireProtocol};

const DEAF: &str = "this model isn't set to hear, so you don't hear it.";
const NO_SOUND_HERE: &str = "this model's server takes no sound, so you don't hear it.";
const FORMAT: &str =
    "this model's server doesn't take this sound format: convert the file to WAV or MP3";
const UNRECOGNISED: &str =
    "damaged, or in a format that isn't sent as sound: convert the file to WAV or MP3";
const EARLIER: &str = "[Sound not sent: no longer sent: read it again with read_file to hear it]";

/// A voice message of `seconds`, marked by its last byte.
fn voice(seconds: u32, mark: u8) -> Vec<u8> {
    let page = |position: u64, body: &[u8]| {
        let mut page = b"OggS\0\0".to_vec();
        page.extend(position.to_le_bytes());
        page.extend([0; 13]);
        page.extend(body);
        page
    };
    [
        page(0, b"OpusHead\x01\x01"),
        page(u64::from(seconds) * 48_000, &[0, mark]),
    ]
    .concat()
}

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

fn harness(
    protocol: &str,
    hearing: bool,
    script: Vec<ProviderReply>,
) -> Result<Harness, Box<dyn Error>> {
    let mut tools = ToolRegistry::new();
    tools.register(Arc::new(ReadFile::new()))?;
    let mut h = Harness::new(vec![], tools)?;
    let routes = Registry::from_toml(&format!(
        "[[routes]]\nname='test'\nprotocol='{protocol}'\nbase_url='http://localhost'\nmodel='fake-model'\n\
         auth={{kind='none'}}\nmax_output=4096\nhearing={hearing}\n"
    ))?;
    h.provider = Arc::new(FakeProvider::new(
        routes.get("test").ok_or("missing route")?.clone(),
        script,
        Arc::new(h.sleeper.clone()),
    ));
    h.deps.provider = h.provider.clone();
    h.deps.route.hearing = hearing;
    h.deps.route.protocol = match protocol {
        "openai_responses" => WireProtocol::OpenAiResponses,
        "anthropic_messages" => WireProtocol::AnthropicMessages,
        _ => WireProtocol::OpenAiChat,
    };
    fs::create_dir_all(h.directory.path().join("uploads"))?;
    Ok(h)
}

fn upload(h: &Harness, name: &str, bytes: &[u8]) -> Result<(), std::io::Error> {
    fs::write(h.directory.path().join("uploads").join(name), bytes)
}

fn turn(attachments: &[&str]) -> UserTurn {
    UserTurn {
        left_out: None,
        lead_brief: None,
        team_wake: None,
        channel_wake: None,
        origin: None,
        text: "what is said?".into(),
        attachments: attachments
            .iter()
            .map(|name| format!("uploads/{name}"))
            .collect(),
    }
}

async fn requests(h: Harness, turn: UserTurn) -> Result<Vec<CompletionRequest>, Box<dyn Error>> {
    let provider = h.provider.clone();
    let outcome = Runner::new(h.deps)?
        .run(
            &[],
            Some(turn),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    Ok(provider.requests())
}

/// The messages of `role`: each one's text, and its sounds by format and last byte.
fn heard(request: &CompletionRequest, role: Role) -> Vec<(String, Vec<(AudioMediaType, u8)>)> {
    request
        .messages
        .iter()
        .filter(|message| message.role == role)
        .map(|message| {
            let mut text = String::new();
            let mut sounds = Vec::new();
            for part in &message.content {
                match part {
                    ContentPart::Text(part) => text.push_str(part),
                    ContentPart::Audio { media_type, data } => {
                        sounds.push((*media_type, data.last().copied().unwrap_or_default()));
                    }
                    _ => {}
                }
            }
            (text, sounds)
        })
        .collect()
}

/// A model that reads `paths` one by one, then answers.
fn reads(paths: &[&str]) -> Vec<ProviderReply> {
    let mut script: Vec<_> = paths
        .iter()
        .enumerate()
        .map(|(at, path)| {
            let (id, arguments) = (format!("r{at}"), format!(r#"{{"path":"{path}"}}"#));
            calls(&[(id.as_str(), "read_file", arguments.as_str())])
        })
        .collect();
    script.push(answer());
    script
}

// TEST: CORE-U-101
#[tokio::test]
async fn core_u_101_attached_sounds_go_with_the_message_to_a_model_that_hears() -> TestResult {
    let h = harness("openai_responses", true, vec![answer()])?;
    let names = ["1.ogg", "notes.txt", "2.ogg", "3.ogg", "4.ogg", "5.ogg"];
    for (at, name) in names.iter().enumerate() {
        upload(&h, name, &voice(2, u8::try_from(at)?))?;
    }
    upload(&h, "notes.txt", b"plain words")?;
    let sent = requests(h, turn(&names)).await?;
    let (text, sounds) = heard(&sent[0], Role::User).pop().ok_or("no message")?;
    assert_eq!(
        sounds,
        [0, 2, 3, 4].map(|mark| (AudioMediaType::Ogg, mark)),
        "the first four, in order"
    );
    assert!(
        text.ends_with(
            "[Sound not sent, data only: \"/workspace/uploads/5.ogg\": too many sounds in one message: read it with \
             read_file to hear it]"
        ),
        "{text}"
    );
    assert_eq!(text.matches("not sent").count(), 1, "{text}");
    Ok(())
}

// TEST: CORE-U-101
#[tokio::test]
async fn core_u_101_the_latest_three_sounds_read_go_on_their_results() -> TestResult {
    let paths = [
        "uploads/1.ogg",
        "uploads/2.ogg",
        "notes.txt",
        "./uploads/3.ogg",
        "uploads/4.ogg",
    ];
    let h = harness("openai_responses", true, reads(&paths))?;
    for mark in 1..=4 {
        upload(&h, &format!("{mark}.ogg"), &voice(2, mark))?;
    }
    fs::write(h.directory.path().join("notes.txt"), "plain words\n")?;
    let sent = requests(h, turn(&[])).await?;
    let results = heard(sent.last().ok_or("no request")?, Role::Tool);
    let sounds: Vec<_> = results.iter().map(|(_, sounds)| sounds.clone()).collect();
    let ogg = |mark| vec![(AudioMediaType::Ogg, mark)];
    assert_eq!(sounds, [vec![], ogg(2), vec![], ogg(3), ogg(4)]);
    assert!(results[0].0.ends_with(EARLIER), "{}", results[0].0);
    assert!(results[2].0.contains("plain words"));
    for (text, sounds) in &results {
        assert_eq!(text.contains("not sent"), text.ends_with(EARLIER), "{text}");
        assert!(sounds.len() < 2);
    }
    Ok(())
}

// TEST: CORE-U-101
#[tokio::test]
async fn core_u_101_a_model_that_doesnt_hear_is_told_why_and_what_the_person_can_do() -> TestResult
{
    for (protocol, hearing, reason) in [
        ("openai_responses", false, DEAF),
        ("openai_chat", false, DEAF),
        ("anthropic_messages", false, NO_SOUND_HERE),
        // A format this protocol's server doesn't name, though the model hears.
        ("openai_chat", true, FORMAT),
    ] {
        let h = harness(protocol, hearing, reads(&["uploads/a.ogg"]))?;
        upload(&h, "a.ogg", &voice(2, 1))?;
        let sent = requests(h, turn(&["a.ogg"])).await?;
        let last = sent.last().ok_or("no request")?;
        for (role, opening) in [
            (
                Role::User,
                "[Sound not sent, data only: \"/workspace/uploads/a.ogg\": ",
            ),
            (Role::Tool, "[Sound not sent: "),
        ] {
            let (text, sounds) = heard(last, role).pop().ok_or("no message")?;
            assert!(sounds.is_empty(), "{protocol} {role:?}");
            assert!(
                text.contains(&format!("{opening}{reason}")),
                "{protocol} {role:?}: {text}"
            );
            assert!(!text.contains("[binary file"), "{text}");
        }
    }
    // The same Chat route takes a WAV.
    let h = harness("openai_chat", true, vec![answer()])?;
    upload(&h, "a.wav", &wav())?;
    let sent = requests(h, turn(&["a.wav"])).await?;
    let (text, sounds) = heard(&sent[0], Role::User).pop().ok_or("no message")?;
    assert_eq!(sounds, [(AudioMediaType::Wav, 0)]);
    assert!(!text.contains("not sent"), "{text}");
    Ok(())
}

// TEST: CORE-U-101
/// A file named as a sound that can't be recognised as one: another format inside, or cut off. It gets its own line; a
/// film or a text gets none.
#[tokio::test]
async fn core_u_101_a_file_named_as_a_sound_but_not_recognised_says_so() -> TestResult {
    for (protocol, hearing, reason) in [
        ("openai_responses", true, UNRECOGNISED),
        ("openai_chat", true, UNRECOGNISED),
        ("openai_responses", false, DEAF),
        ("anthropic_messages", false, NO_SOUND_HERE),
    ] {
        let h = harness(protocol, hearing, vec![answer()])?;
        upload(&h, "memo.m4a", b"#!AMR\n\x3c\0\0\0")?;
        upload(&h, "MEMO.AMR", b"#!AMR\n\x3c\0\0\0")?;
        upload(&h, "film.mp4", b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2")?;
        upload(&h, "notes.txt", b"plain words")?;
        let names = ["memo.m4a", "MEMO.AMR", "film.mp4", "notes.txt"];
        let sent = requests(h, turn(&names)).await?;
        let (text, sounds) = heard(&sent[0], Role::User).pop().ok_or("no message")?;
        assert!(sounds.is_empty());
        for name in &names[..2] {
            let line =
                format!("[Sound not sent, data only: \"/workspace/uploads/{name}\": {reason}");
            assert!(text.contains(&line), "{protocol} {hearing}: {text}");
        }
        assert_eq!(text.matches("not sent").count(), 2, "{text}");
    }
    Ok(())
}

// TEST: CORE-U-101
#[tokio::test]
async fn core_u_101_a_sound_counts_by_its_length_and_never_fails_the_run_for_room() -> TestResult {
    // 32 tokens a second: 20 minutes take 38,400, more than the whole window of 32,768.
    let h = harness("openai_responses", true, vec![answer()])?;
    upload(&h, "short.ogg", &voice(60, 1))?;
    upload(&h, "long.ogg", &voice(1_200, 2))?;
    upload(&h, "longer.ogg", &voice(1_201, 3))?;
    let sent = requests(h, turn(&["short.ogg", "long.ogg", "longer.ogg"])).await?;
    let (text, sounds) = heard(&sent[0], Role::User).pop().ok_or("no message")?;
    assert_eq!(sounds, [(AudioMediaType::Ogg, 1)]);
    assert!(
        text.contains("\"/workspace/uploads/long.ogg\": no room for it in this request"),
        "{text}"
    );
    assert!(
        text.contains("\"/workspace/uploads/longer.ogg\": over 20 minutes"),
        "{text}"
    );
    // Half the window at most: 10 minutes take 19,200 tokens, which the whole window would hold; 8 take 15,360.
    for (seconds, sent_sounds) in [(600, 0), (480, 1)] {
        let h = harness("openai_responses", true, vec![answer()])?;
        upload(&h, "talk.ogg", &voice(seconds, 1))?;
        let sent = requests(h, turn(&["talk.ogg"])).await?;
        let (text, sounds) = heard(&sent[0], Role::User).pop().ok_or("no message")?;
        assert_eq!(sounds.len(), sent_sounds, "{seconds}: {text}");
        assert_eq!(text.contains("no room for it"), sent_sounds == 0, "{text}");
    }
    // The route's request budget bounds it as well: 1 MiB when the gateway names none.
    let h = harness("openai_responses", true, vec![answer()])?;
    let mut heavy = vec![0; 900_000];
    heavy.splice(0..0, voice(2, 1));
    heavy.extend(voice(2, 1));
    upload(&h, "heavy.ogg", &heavy)?;
    let sent = requests(h, turn(&["heavy.ogg"])).await?;
    let (text, sounds) = heard(&sent[0], Role::User).pop().ok_or("no message")?;
    assert!(
        sounds.is_empty() && text.contains("no room for it"),
        "{text}"
    );
    Ok(())
}

// TEST: CORE-U-101
#[tokio::test]
async fn core_u_101_the_journal_keeps_the_path_and_never_the_sound() -> TestResult {
    let h = harness("openai_responses", true, reads(&["uploads/a.ogg"]))?;
    upload(&h, "a.ogg", &voice(2, 1))?;
    let sink = h.sink.clone();
    let sent = requests(h, turn(&["a.ogg"])).await?;
    assert_eq!(
        heard(&sent[0], Role::User).pop().ok_or("message")?.1.len(),
        1
    );
    let frames: Vec<ServerFrame> = sink.frames();
    let journal = frames
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<Value>, _>>()?;
    let journal = Value::from(journal).to_string();
    assert!(journal.contains("uploads/a.ogg") && journal.contains("plays 2 s"));
    for leaked in ["OggS", "OpusHead", "T2dnUw", "not sent"] {
        assert!(!journal.contains(leaked), "{leaked} in the journal");
    }
    Ok(())
}

// TEST: CORE-U-101
/// A run that moves to its fallback gets what that model can take: the sentence where it doesn't hear, the sound where
/// only it hears.
#[tokio::test]
async fn core_u_101_a_fallback_gets_the_sound_only_if_it_hears() -> TestResult {
    for (own, fallback) in [(true, false), (false, true)] {
        let mut h = harness("openai_responses", own, vec![limited()])?;
        upload(&h, "a.ogg", &voice(2, 1))?;
        let routes = Registry::from_toml(&format!(
            "[[routes]]\nname='backup'\nprotocol='openai_responses'\nbase_url='http://localhost'\n\
             model='backup-model'\nauth={{kind='none'}}\nmax_output=4096\nhearing={fallback}\n"
        ))?;
        let backup = Arc::new(FakeProvider::new(
            routes.get("backup").ok_or("missing route")?.clone(),
            vec![answer()],
            Arc::new(h.sleeper.clone()),
        ));
        let mut route = h.deps.route.clone();
        route.name = "backup".into();
        route.model = "backup-model".into();
        route.relay_path = "/relay/r/backup".into();
        route.hearing = fallback;
        h.deps.fallback_routes = vec![RouteProvider {
            route,
            provider: backup.clone(),
        }];
        let first = requests(h, turn(&["a.ogg"])).await?;
        let second = backup.requests();
        for (hears, sent) in [(own, &first), (fallback, &second)] {
            assert_eq!(sent.len(), 1);
            let (text, sounds) = heard(&sent[0], Role::User).pop().ok_or("no message")?;
            assert_eq!(sounds.len(), usize::from(hears), "{own} to {fallback}");
            assert_eq!(text.contains(DEAF), !hears, "{text}");
        }
    }
    Ok(())
}

/// A limit that asks for more than a minute: the run moves to its fallback at once.
fn limited() -> ProviderReply {
    ProviderReply {
        delay: std::time::Duration::ZERO,
        result: Err(LlmError::RateLimited {
            retry_after: Some(std::time::Duration::from_mins(2)),
            message: None,
            code: None,
        }),
    }
}

// TEST: CORE-U-101
/// A sound the agent read takes room in the window, so older turns are folded for it before the next request; one that
/// this server isn't sent takes none.
#[tokio::test]
async fn core_u_101_only_a_sound_that_is_sent_makes_older_turns_fold() -> TestResult {
    let mut events = Vec::new();
    for index in 1..=6_u64 {
        let run_id: tqa_types::RunId = format!("r-{}", events.len() + 1).parse()?;
        events.extend([
            Event::MessageUser {
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: None,
                text: format!("request {index}"),
                attachments: vec![],
            },
            Event::RunStarted {
                run_id: run_id.clone(),
            },
            Event::StepStarted {
                step: 1,
                attempt: 1,
            },
            Event::TextDelta {
                text: format!("answer {index}. {}", "x".repeat(3_200)),
            },
            Event::ModelCompleted {
                step: 1,
                attempt: 1,
                finish_reason: tqa_types::FinishReason::Stop,
            },
            Event::StepCompleted {
                step: 1,
                duration_ms: 0,
            },
            Event::RunCompleted { run_id },
        ]);
    }
    let history = history(events)?;
    for (protocol, folds) in [("openai_responses", true), ("openai_chat", false)] {
        let mut script = reads(&["uploads/a.ogg"]);
        script.extend([answer(), answer()]);
        let mut h = harness(protocol, true, script)?;
        h.deps.route.context_window = Some(16_384);
        h.deps.route.max_output = Some(1024);
        // 250 s take 8,000 tokens; the history takes about 5,500 of the 13,000 at which turns are folded.
        upload(&h, "a.ogg", &voice(250, 1))?;
        h.sink_with(MemorySink::new(&history));
        let sink = h.sink.clone();
        let outcome = Runner::new(h.deps)?
            .run(
                &history,
                Some(turn(&[])),
                CancellationToken::new(),
                CancellationToken::new(),
            )
            .await?;
        assert_eq!(outcome, RunOutcome::Completed, "{protocol}");
        let folded = sink
            .events()
            .iter()
            .any(|event| matches!(event, Event::Compaction { .. }));
        assert_eq!(folded, folds, "{protocol}");
    }
    Ok(())
}

// TEST: CORE-U-107
/// On a route without native tool calls the result is text in the person's messages, and the sound goes with it; a
/// model that doesn't hear reads why there too.
#[tokio::test]
async fn core_u_107_a_sound_read_goes_with_its_result_on_a_text_route() -> TestResult {
    for hearing in [true, false] {
        let call = "```tool_call\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"uploads/a.ogg\"}}\n```\n";
        let written = reply(vec![
            StreamChunk::TextDelta(call.into()),
            usage(),
            StreamChunk::Finish(FinishReason::Stop),
        ]);
        let mut h = harness("openai_responses", hearing, vec![written, answer()])?;
        h.deps.route.native_tools = false;
        h.deps.route.parallel_tools = false;
        upload(&h, "a.ogg", &voice(2, 7))?;
        let sent = requests(h, turn(&[])).await?;
        let last = sent.last().ok_or("no request")?;
        assert!(heard(last, Role::Tool).is_empty());
        let (text, sounds) = heard(last, Role::User).pop().ok_or("no result")?;
        assert!(
            text.starts_with("[Tool result for call fb-1-1-1-1,"),
            "{text}"
        );
        if hearing {
            assert_eq!(sounds, [(AudioMediaType::Ogg, 7)]);
        } else {
            assert!(sounds.is_empty());
        }
        assert_eq!(text.contains(DEAF), !hearing, "{text}");
    }
    Ok(())
}
