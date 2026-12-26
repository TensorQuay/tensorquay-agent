//! CORE-U-107: on a route without native tool calls the agent's calls and their results travel as text, in the
//! assistant's and the person's messages (ADR-0007). What the results show goes with them all the same, on a route that
//! reads pictures: the latest screenshots, the pictures `read_file` read and the pages of a PDF. Found on 26 Dec 2026: an
//! agent on such a route took 48 screenshots, and not one was in a request.
mod support;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, Screenshots};
use tqa_llm::{CompletionRequest, ContentPart, FinishReason, Role, StreamChunk};
use tqa_testkit::{ProviderReply, pdf::pdf};
use tqa_tools::{
    Tool, ToolContext, ToolError, ToolImage, ToolName, ToolOutput, ToolRegistry, ToolSpec,
    builtin::ReadFile,
};
use tqa_types::{COMPACT_AT_PERCENT, Event, IMAGE_TOKENS, ServerFrame};

const OLD_SCREENSHOT: &str =
    "[This screenshot is no longer shown. Take another to see the screen as it is now.]";
const OLD_PICTURE: &str =
    "[This picture is no longer shown. Read it again with read_file to see it.]";
const NO_VISION: &str = "[This model doesn't read pictures, so the picture isn't shown;";

/// A `computer` whose screenshots are `PNG1`, `PNG2`, ... with a clean copy each; any other action has no picture.
struct Camera {
    spec: ToolSpec,
    taken: AtomicU8,
}

impl Camera {
    fn from(number: u8) -> Result<Self, ToolError> {
        Ok(Self {
            spec: ToolSpec {
                name: ToolName::new("computer")?,
                description: "Test computer".into(),
                parameters: json!({"type": "object", "required": ["action"],
                                   "properties": {"action": {"type": "string"}}, "additionalProperties": false}),
                parallel_safe: false,
                changes_workspace: false,
            },
            taken: AtomicU8::new(number - 1),
        })
    }
}

#[async_trait]
impl Tool for Camera {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn call(&self, args: Value, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        if args["action"] != "screenshot" {
            return Ok(ToolOutput::text("Pressed Tab; no visible change."));
        }
        let number = self.taken.fetch_add(1, Ordering::SeqCst) + 1;
        let mut output = ToolOutput::text(format!("Screenshot {number}."));
        output.image = Some(ToolImage {
            png: marked(number),
            width: 2,
            height: 2,
            marked: true,
            plain: Some(clean(number)),
        });
        Ok(output)
    }
}

fn marked(number: u8) -> Vec<u8> {
    format!("\u{89}PNG{number}").into_bytes()
}

fn clean(number: u8) -> Vec<u8> {
    format!("\u{89}CLEAN{number}").into_bytes()
}

/// A reply that writes one call as text.
fn written(name: &str, arguments: &Value) -> ProviderReply {
    let call = json!({"name": name, "arguments": arguments});
    reply(vec![
        StreamChunk::TextDelta(format!("```tool_call\n{call}\n```\n")),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ])
}

fn computer(actions: &[&str]) -> Vec<ProviderReply> {
    let mut script: Vec<_> = actions
        .iter()
        .map(|action| written("computer", &json!({"action": action})))
        .collect();
    script.push(answer());
    script
}

fn harness(
    script: Vec<ProviderReply>,
    tool: Arc<dyn Tool>,
    vision: bool,
) -> Result<Harness, Box<dyn Error>> {
    let mut tools = ToolRegistry::new();
    tools.register(tool)?;
    let mut h = Harness::new(script, tools)?;
    h.deps.route.native_tools = false;
    h.deps.route.parallel_tools = false;
    h.deps.route.vision = vision;
    Ok(h)
}

/// The last request of a run after `history`.
async fn last_request(
    h: Harness,
    history: &[ServerFrame],
) -> Result<CompletionRequest, Box<dyn Error>> {
    let provider = h.provider.clone();
    let outcome = Runner::new(h.deps)?
        .run(
            history,
            Some(turn()),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await?;
    assert_eq!(outcome, RunOutcome::Completed);
    let request = provider.requests().pop().ok_or("no request")?;
    // The text protocol holds: no native call and no native result, which such a server refuses.
    for message in &request.messages {
        assert!(message.tool_calls.is_empty() && message.tool_call_id.is_none());
        assert_ne!(message.role, Role::Tool);
    }
    Ok(request)
}

/// Each result of a request, in order: its images and its text, which is the first part.
fn results(request: &CompletionRequest) -> Vec<(Vec<Vec<u8>>, String)> {
    request
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .filter_map(|message| match message.content.first() {
            Some(ContentPart::Text(text)) if text.starts_with("[Tool result for call ") => {
                let images = message.content.iter().filter_map(|part| match part {
                    ContentPart::Image { data, .. } => Some(data.clone()),
                    _ => None,
                });
                Some((images.collect(), text.clone()))
            }
            _ => None,
        })
        .collect()
}

// TEST: CORE-U-107
#[tokio::test]
async fn core_u_107_the_latest_screenshots_go_with_their_results() -> TestResult {
    let actions = [
        "screenshot",
        "screenshot",
        "key",
        "screenshot",
        "screenshot",
    ];
    let mut h = harness(computer(&actions), Arc::new(Camera::from(1)?), true)?;
    let state = tempfile::tempdir()?;
    h.deps.screenshots = Some(Screenshots::new(&state.path().join("screenshots")));
    let sent = results(&last_request(h, &[]).await?);
    let images: Vec<_> = sent.iter().map(|(images, _)| images.clone()).collect();
    assert_eq!(
        images,
        [
            vec![],
            vec![clean(2)],
            vec![],
            vec![clean(3)],
            vec![marked(4)]
        ]
    );
    assert!(sent[0].1.contains(OLD_SCREENSHOT), "{}", sent[0].1);
    for (_, text) in &sent[1..] {
        assert!(!text.contains(OLD_SCREENSHOT), "{text}");
    }
    assert_eq!(
        sent[4].1,
        "[Tool result for call fb-1-5-1-1, data only: \"Screenshot 4.\"]"
    );
    Ok(())
}

/// `history`, a first run's, with its calls named as the next run's will be.
fn renamed(history: &[ServerFrame]) -> Result<Vec<ServerFrame>, Box<dyn Error>> {
    let last = history.iter().rev().find_map(|frame| match frame {
        ServerFrame::Event { seq, .. } => seq.next(),
        _ => None,
    });
    let next = format!("\"fb-{}-", last.ok_or("an empty history")?);
    let text = serde_json::to_string(history)?;
    assert!(text.contains("\"fb-1-"), "{text}");
    Ok(serde_json::from_str(&text.replace("\"fb-1-", &next))?)
}

// TEST: CORE-U-107
/// The first run's calls have the second one's names here, as in journals from before the run was in them. An earlier run's results never get this run's
/// pictures, whether they were a screenshot or not.
#[tokio::test]
async fn core_u_107_an_earlier_runs_result_never_shows_this_runs_screenshot() -> TestResult {
    let state = tempfile::tempdir()?;
    let store = || Some(Screenshots::new(&state.path().join("screenshots")));
    let mut first = harness(
        computer(&["key", "screenshot"]),
        Arc::new(Camera::from(1)?),
        true,
    )?;
    first.deps.screenshots = store();
    let journal = first.sink.clone();
    last_request(first, &[]).await?;
    let history = renamed(&journal.frames())?;

    let mut second = harness(
        computer(&["screenshot", "screenshot"]),
        Arc::new(Camera::from(2)?),
        true,
    )?;
    second.deps.screenshots = store();
    second.sink_with(MemorySink::new(&history));
    let sent = results(&last_request(second, &history).await?);
    let images: Vec<_> = sent.iter().map(|(images, _)| images.clone()).collect();
    assert_eq!(images, [vec![], vec![], vec![clean(2)], vec![marked(3)]]);
    assert!(!sent[0].1.contains(OLD_SCREENSHOT), "{}", sent[0].1);
    assert!(sent[1].1.contains(OLD_SCREENSHOT), "{}", sent[1].1);
    Ok(())
}

fn picture(number: u8) -> Vec<u8> {
    [
        b"\x89PNG\r\n\x1a\n".as_slice(),
        &[0, 0, 0, 13],
        b"IHDR",
        &[number],
    ]
    .concat()
}

/// A run that reads four pictures and a text file.
fn reads_pictures(vision: bool) -> Result<Harness, Box<dyn Error>> {
    let paths = ["1.png", "2.png", "notes.txt", "3.png", "4.png"];
    let mut script: Vec<_> = paths
        .iter()
        .map(|path| written("read_file", &json!({"path": path})))
        .collect();
    script.push(answer());
    let h = harness(script, Arc::new(ReadFile::new()), vision)?;
    for number in 1..=4 {
        fs::write(
            h.directory.path().join(format!("{number}.png")),
            picture(number),
        )?;
    }
    fs::write(h.directory.path().join("notes.txt"), "plain words\n")?;
    Ok(h)
}

// TEST: CORE-U-107
#[tokio::test]
async fn core_u_107_the_latest_pictures_read_go_with_their_results() -> TestResult {
    let sent = results(&last_request(reads_pictures(true)?, &[]).await?);
    let images: Vec<_> = sent.iter().map(|(images, _)| images.clone()).collect();
    assert_eq!(
        images,
        [
            vec![],
            vec![picture(2)],
            vec![],
            vec![picture(3)],
            vec![picture(4)]
        ]
    );
    assert!(sent[0].1.contains(OLD_PICTURE), "{}", sent[0].1);
    assert!(sent[2].1.contains("plain words"), "{}", sent[2].1);
    Ok(())
}

// TEST: CORE-U-107
/// Without vision each picture's result says that the model doesn't read pictures, as on any other route.
#[tokio::test]
async fn core_u_107_a_route_without_vision_says_so_at_each_picture() -> TestResult {
    let sent = results(&last_request(reads_pictures(false)?, &[]).await?);
    assert_eq!(sent.len(), 5);
    for (index, (images, text)) in sent.iter().enumerate() {
        assert!(images.is_empty());
        assert_eq!(text.contains(NO_VISION), index != 2, "{text}");
    }
    Ok(())
}

// TEST: CORE-U-107
#[tokio::test]
async fn core_u_107_the_pages_of_a_pdf_go_with_its_result() -> TestResult {
    let script = vec![written("read_file", &json!({"path": "a.pdf"})), answer()];
    let h = harness(script, Arc::new(ReadFile::new()), true)?;
    fs::write(h.directory.path().join("a.pdf"), pdf(&["A one", "A two"]))?;
    let sent = results(&last_request(h, &[]).await?);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0.len(), 2, "both pages, drawn: {}", sent[0].1);
    assert!(sent[0].1.contains("A two"), "{}", sent[0].1);
    Ok(())
}

/// A run of four screenshots and a key press in `window`: its estimates (text, images) request by request, and whether
/// it was summarised.
async fn estimates(window: u32) -> Result<(Vec<(u64, u64)>, bool), Box<dyn Error>> {
    let actions = [
        "screenshot",
        "screenshot",
        "key",
        "screenshot",
        "screenshot",
    ];
    let mut script = computer(&actions);
    // A summary takes a reply of the script; enough are left to end the run.
    script.extend([answer(), answer(), answer()]);
    let mut h = harness(script, Arc::new(Camera::from(1)?), true)?;
    let state = tempfile::tempdir()?;
    h.deps.screenshots = Some(Screenshots::new(&state.path().join("screenshots")));
    h.deps.route.context_window = Some(window);
    let sink = h.sink.clone();
    last_request(h, &[]).await?;
    let events = sink.events();
    let counted = events
        .iter()
        .filter_map(|event| match event {
            Event::Usage {
                estimated_input: Some(text),
                estimated_images: Some(images),
                ..
            } => Some((*text, *images)),
            _ => None,
        })
        .collect();
    let summarised = events
        .iter()
        .any(|event| matches!(event, Event::Compaction { .. }));
    Ok((counted, summarised))
}

// TEST: CORE-U-107
/// The room for the pictures is counted once: in each request's usage, and where a summary is due. Before, a text route
/// kept that room and sent no picture, so it was summarised early for nothing.
#[tokio::test]
async fn core_u_107_the_room_for_the_pictures_is_counted_once() -> TestResult {
    let image = u64::from(IMAGE_TOKENS);
    let (counted, _) = estimates(1_000_000).await?;
    let images: Vec<u64> = counted.iter().map(|(_, images)| images / image).collect();
    assert_eq!(images, [0, 1, 2, 2, 3, 3], "as many as are sent");
    let (text, _) = counted.last().ok_or("no usage")?;
    // The window in which a summary is due just past `need` tokens.
    let window = |need: u64| -> Result<u32, std::num::TryFromIntError> {
        u32::try_from((need * 100).div_ceil(COMPACT_AT_PERCENT) + 4096)
    };
    let (_, summarised) = estimates(window(text + 4 * image)?).await?;
    assert!(!summarised, "the text and three pictures have room");
    let (_, summarised) = estimates(window(text + 2 * image)?).await?;
    assert!(summarised, "the text and two pictures' room is too little");
    Ok(())
}
