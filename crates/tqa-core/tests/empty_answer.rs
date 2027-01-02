//! An agent that has nothing to say isn't a failure: an empty answer is asked for once more, in words, and a run that did what
//! it was opened for completes without a closing message (CORE-E-081 to CORE-E-084).
mod support;
use serde_json::Value;
use std::sync::Arc;
use support::*;
use tokio_util::sync::CancellationToken;
use tqa_core::{RunOutcome, Runner, UserTurn};
use tqa_llm::{ContentPart, FinishReason, LlmError, Message, Role, StreamChunk};
use tqa_testkit::{FakeTool, FakeToolReply, ProviderReply};
use tqa_tools::{Tool, ToolContext, ToolError, ToolOutput, ToolRegistry, ToolSpec};
use tqa_types::{ChannelWake, ErrorCode, Event, ServerFrame, TurnOrigin};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// What a run left behind: its end, its events, and the last message of each request with its role.
struct Ran {
    outcome: RunOutcome,
    events: Vec<Event>,
    frames: Vec<ServerFrame>,
    asked: Vec<(Role, String)>,
}

impl Ran {
    fn retries(&self) -> Vec<&str> {
        fn reason(event: &Event) -> Option<&str> {
            match event {
                Event::ProviderRetry { reason, .. } => Some(reason),
                _ => None,
            }
        }
        self.events.iter().filter_map(reason).collect()
    }
    fn usages(&self) -> usize {
        let usage = |event: &&Event| matches!(event, Event::Usage { .. });
        self.events.iter().filter(usage).count()
    }
}

fn words(message: &Message) -> String {
    let text = |part: &ContentPart| match part {
        ContentPart::Text(text) => Some(text.clone()),
        _ => None,
    };
    message.content.iter().filter_map(text).collect()
}

/// Plays `script` for `turn` after `before`, with a tool to work with and, for a helper, the one that reaches its lead.
async fn ran(
    before: &[ServerFrame],
    turn: Option<UserTurn>,
    script: Vec<ProviderReply>,
    (helper, native): (bool, bool),
) -> Result<Ran> {
    let work = || (0..4).map(|_| output("nothing new", 0)).collect();
    let mut tools = vec![
        fake("read_file", true, work())?,
        fake("channel_post", false, work())?,
    ];
    if helper {
        tools.push(fake("send_to_lead", false, work())?);
    }
    ran_with(before, turn, script, (tools, native)).await
}

async fn ran_with(
    before: &[ServerFrame],
    turn: Option<UserTurn>,
    script: Vec<ProviderReply>,
    (tools, native): (Vec<Arc<FakeTool>>, bool),
) -> Result<Ran> {
    ran_in(before, turn, script, (registry(&tools)?, native)).await
}

async fn ran_in(
    before: &[ServerFrame],
    turn: Option<UserTurn>,
    script: Vec<ProviderReply>,
    (tools, native): (ToolRegistry, bool),
) -> Result<Ran> {
    let mut h = Harness::new(script, tools)?;
    h.deps.route.native_tools = native;
    h.sink_with(MemorySink::new(before));
    let (sink, provider, clock) = (h.sink.clone(), h.provider.clone(), h.clock.clone());
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let runner = Runner::new(h.deps)?;
    let outcome = drive(runner.run(before, turn, cancel, shutdown), &clock).await??;
    let asked = provider
        .requests()
        .iter()
        .filter_map(|request| request.messages.last())
        .map(|message| (message.role, words(message)))
        .collect();
    Ok(Ran {
        outcome,
        events: sink.events(),
        frames: sink.frames(),
        asked,
    })
}

const NATIVE: (bool, bool) = (false, true);

fn silent() -> ProviderReply {
    reply(vec![usage(), StreamChunk::Finish(FinishReason::Stop)])
}

fn ended(finish: FinishReason) -> ProviderReply {
    reply(vec![usage(), StreamChunk::Finish(finish)])
}

fn tool_error(error: ToolError) -> FakeToolReply {
    FakeToolReply {
        delay: std::time::Duration::ZERO,
        result: Err(error),
    }
}

fn thought() -> ProviderReply {
    reply(vec![
        StreamChunk::ReasoningDelta("Nothing new, so I stay silent.".into()),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ])
}

fn work(tool: &str) -> ProviderReply {
    calls(&[("a", tool, r#"{"path":"a"}"#)])
}

fn from(origin: TurnOrigin) -> UserTurn {
    UserTurn {
        origin: Some(Box::new(origin)),
        ..turn()
    }
}

fn watcher() -> UserTurn {
    from(TurnOrigin::Watcher {
        watcher: "w1".into(),
    })
}

fn in_a_channel() -> Result<UserTurn> {
    let channel = "00000000-0000-4000-8000-000000000002".parse()?;
    Ok(UserTurn {
        channel_wake: Some(Box::new(ChannelWake { channel, after: 7 })),
        ..turn()
    })
}

fn asked_empty() -> Event {
    Event::ProviderRetry {
        attempt: 1,
        delay_ms: 2000,
        reason: "empty_response".into(),
        provider_message: None,
        provider_code: None,
        fallback_problem: None,
    }
}

fn failed(ran: &Ran) -> bool {
    matches!(&ran.outcome, RunOutcome::Failed { code: ErrorCode::ProviderError, reason }
        if reason.starts_with("empty_response"))
}

// TEST: CORE-E-081
/// Silent after its work, asked once more and silent again: the run completes, each try's usage counted once.
#[tokio::test]
async fn core_e_081_silence_after_work_completes_the_run() -> TestResult {
    for quiet in [silent, thought] {
        let script = vec![work("read_file"), quiet(), quiet()];
        let ran = ran(&[], Some(turn()), script, NATIVE).await?;
        assert_eq!(ran.outcome, RunOutcome::Completed);
        assert_eq!(ran.retries(), ["empty_response"]);
        assert_eq!((ran.asked.len(), ran.usages()), (3, 3));
        assert_closed(&ran.frames)?;
    }
    Ok(())
}

/// A team tool as a task outside a team has it: known by name, so a call is refused in words, and never offered.
struct Refused(ToolSpec);

#[async_trait::async_trait]
impl Tool for Refused {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn offered(&self) -> bool {
        false
    }
    async fn call(&self, _: Value, _: &ToolContext) -> std::result::Result<ToolOutput, ToolError> {
        Err(ToolError::Unsupported("this task is in no team".into()))
    }
}

// TEST: CORE-E-081
/// A task outside a team knows the helpers' tool, to refuse it in words: that makes it no helper, whose lead waits.
#[tokio::test]
async fn core_e_081_a_tool_that_is_not_offered_makes_no_helper() -> TestResult {
    let read = fake("read_file", true, vec![output("nothing new", 0)])?;
    let mut tools = registry(&[read])?;
    tools.register(Arc::new(Refused(spec("send_to_lead", false)?)))?;
    let script = vec![work("read_file"), silent(), silent(), silent()];
    let ran = ran_in(&[], Some(turn()), script, (tools, true)).await?;
    assert_eq!(ran.outcome, RunOutcome::Completed);
    assert_eq!(ran.asked.len(), 3);
    Ok(())
}

// TEST: CORE-E-081
/// A watcher's lines may need nothing at all: its run completes without any work.
#[tokio::test]
async fn core_e_081_a_watchers_wake_may_be_met_with_silence() -> TestResult {
    let ran = ran(&[], Some(watcher()), vec![silent(), silent()], NATIVE).await?;
    assert_eq!(ran.outcome, RunOutcome::Completed);
    assert_eq!(ran.asked.len(), 2);
    Ok(())
}

// TEST: CORE-E-081
/// A helper whose lead heard from it in this run has said what it had to say, and so has a channel's member that posted.
#[tokio::test]
async fn core_e_081_an_agent_is_done_once_those_who_wait_heard_from_it() -> TestResult {
    for (turn, tool, helper) in [
        (turn(), "send_to_lead", true),
        (in_a_channel()?, "channel_post", false),
    ] {
        let script = vec![work(tool), silent(), silent()];
        let ran = ran(&[], Some(turn), script, (helper, true)).await?;
        assert_eq!(ran.outcome, RunOutcome::Completed, "{tool}");
    }
    Ok(())
}

// TEST: CORE-E-081
/// A helper's own watcher that reports nothing new is no failure either: it still watches, and its lead isn't told by a red
/// run but, if it waits, by the team's own rule for a member that fell still.
#[tokio::test]
async fn core_e_081_a_helpers_own_watcher_may_be_met_with_silence() -> TestResult {
    let script = vec![silent(), silent()];
    let ran = ran(&[], Some(watcher()), script, (true, true)).await?;
    assert_eq!(ran.outcome, RunOutcome::Completed);
    assert_eq!(ran.asked.len(), 2);
    Ok(())
}

// TEST: CORE-E-081
/// A command that ran is work, also one that ended badly.
#[tokio::test]
async fn core_e_081_a_command_that_ended_badly_is_work() -> TestResult {
    let mut failed = output("no match", 0);
    if let Ok(output) = &mut failed.result {
        output.exit_code = Some(1);
    }
    for reply in [failed, tool_error(ToolError::Timeout)] {
        let script = vec![work("shell"), silent(), silent()];
        let tools = vec![fake("shell", false, vec![reply])?];
        let ran = ran_with(&[], Some(turn()), script, (tools, true)).await?;
        assert_eq!(ran.outcome, RunOutcome::Completed);
    }
    Ok(())
}

// TEST: CORE-E-081
/// The agent is asked in the step that is silent: a notice from an earlier step, also one before a restart, doesn't count.
#[tokio::test]
async fn core_e_081_each_step_is_asked_for_itself() -> TestResult {
    let script = vec![silent(), work("read_file"), silent(), silent()];
    let whole = ran(&[], Some(turn()), script, NATIVE).await?;
    assert_eq!(whole.outcome, RunOutcome::Completed);
    assert_eq!(whole.asked.len(), 4);
    let second = whole.frames.iter().position(|frame| {
        matches!(
            frame,
            ServerFrame::Event {
                event: Event::StepStarted { step: 2, .. },
                ..
            }
        )
    });
    let before = &whole.frames[..second.ok_or("no second step")?];
    let resumed = ran(before, None, vec![silent(), silent()], NATIVE).await?;
    assert_eq!(resumed.outcome, RunOutcome::Completed);
    assert_eq!(resumed.asked.len(), 2);
    Ok(())
}

// TEST: CORE-E-081
/// The runtime stopped after the notice was journaled: the next one asks once, not from the beginning.
#[tokio::test]
async fn core_e_081_a_restart_does_not_begin_the_tries_again() -> TestResult {
    let mut events = initial()?;
    if let Some(Event::MessageUser { origin, .. }) = events.first_mut() {
        *origin = watcher().origin;
    }
    events.push(asked_empty());
    let before = history(events)?;
    let ran = ran(&before, None, vec![silent(), silent()], NATIVE).await?;
    assert_eq!(ran.outcome, RunOutcome::Completed);
    assert_eq!(ran.asked.len(), 1);
    Ok(())
}

// TEST: CORE-E-082
/// Nothing was done for the person who asked: three tries in all, then it fails.
#[tokio::test]
async fn core_e_082_silence_without_work_fails_after_three_tries() -> TestResult {
    let script = vec![silent(), silent(), silent(), answer()];
    let ran = ran(&[], Some(turn()), script, NATIVE).await?;
    assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
    assert_eq!(ran.asked.len(), 3);
    Ok(())
}

// TEST: CORE-E-082
/// Somebody waits for these words: a helper's lead that heard nothing, another task that asked, and a channel nobody posted
/// in. Only a failed run tells them.
#[tokio::test]
async fn core_e_082_silence_toward_someone_who_waits_fails() -> TestResult {
    let asked = from(TurnOrigin::Task {
        task: "00000000-0000-4000-8000-000000000001".parse()?,
        title: "Asks".into(),
        hop: 1,
    });
    for (turn, helper) in [(turn(), true), (asked, false), (in_a_channel()?, false)] {
        let script = vec![work("read_file"), silent(), silent(), silent(), answer()];
        let ran = ran(&[], Some(turn), script, (helper, true)).await?;
        assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
        assert_eq!(ran.asked.len(), 4);
    }
    Ok(())
}

// TEST: CORE-E-082
/// A report the tool refused never reached the lead.
#[tokio::test]
async fn core_e_082_a_refused_report_was_not_heard() -> TestResult {
    let refused = fake(
        "send_to_lead",
        false,
        vec![tool_error(ToolError::Io("the link is away".into()))],
    )?;
    let script = vec![work("send_to_lead"), silent(), silent(), silent(), answer()];
    let ran = ran_with(&[], Some(turn()), script, (vec![refused], true)).await?;
    assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
    Ok(())
}

// TEST: CORE-E-082
/// A call that was refused or couldn't be made did nothing for the person who asked, and neither did one whose sandbox
/// stopped while it ran.
#[tokio::test]
async fn core_e_082_a_call_that_did_not_run_is_no_work() -> TestResult {
    for error in [
        ToolError::Denied("not in this task".into()),
        ToolError::NotFound,
        ToolError::Io("the link is away".into()),
    ] {
        let script = vec![work("read_file"), silent(), silent(), silent(), answer()];
        let tools = vec![fake("read_file", true, vec![tool_error(error)])?];
        let ran = ran_with(&[], Some(turn()), script, (tools, true)).await?;
        assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
        assert_eq!(ran.asked.len(), 4);
    }
    let whole = ran(&[], Some(turn()), vec![work("read_file"), answer()], NATIVE).await?;
    let ends = |frame: &ServerFrame| {
        let end = |event: &Event| matches!(event, Event::ToolOutput { .. } | Event::ToolEnd { .. });
        matches!(frame, ServerFrame::Event { event, .. } if end(event))
    };
    let at = whole.frames.iter().position(ends).ok_or("no end")?;
    let script = vec![silent(), silent(), silent(), answer()];
    let ran = ran(&whole.frames[..at], None, script, NATIVE).await?;
    assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
    Ok(())
}

// TEST: CORE-E-082
/// Between two empty answers the model wrote a call as text that couldn't be read, and was asked for that call instead: the
/// second silence is the first after those words, so it is asked about too.
#[tokio::test]
async fn core_e_082_silence_after_another_correction_is_asked_about() -> TestResult {
    let cut = "<function-call>\n{\n  \"name\": \"read_file\",\n  \"arguments\": {\n    \"path\": \n}\n</function-call>";
    let cut = reply(vec![
        StreamChunk::TextDelta(cut.into()),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ]);
    let script = vec![work("read_file"), silent(), cut, silent(), silent()];
    let ran = ran(&[], Some(turn()), script, NATIVE).await?;
    let text_call = "fallback_parse: text_call";
    assert_eq!(
        ran.retries(),
        ["empty_response", text_call, "empty_response"]
    );
    assert!(!ran.asked[3].1.starts_with(NOTICE), "{:?}", ran.asked);
    assert!(ran.asked[4].1.starts_with(NOTICE), "{:?}", ran.asked);
    assert_eq!(ran.outcome, RunOutcome::Completed);
    Ok(())
}

// TEST: CORE-E-082
/// The work of an earlier turn says nothing of what this message asked for.
#[tokio::test]
async fn core_e_082_an_earlier_turns_work_is_not_this_ones() -> TestResult {
    let before = ran(&[], Some(turn()), vec![work("read_file"), answer()], NATIVE).await?;
    let script = vec![silent(), silent(), silent(), answer()];
    let ran = ran(&before.frames, Some(turn()), script, NATIVE).await?;
    assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
    assert_eq!(ran.asked.len(), 3);
    Ok(())
}

// TEST: CORE-E-082
/// Only an answer its provider calls finished is silence: never a filtered, a broken off or an unexplained one.
#[tokio::test]
async fn core_e_082_an_unfinished_answer_is_no_silence() -> TestResult {
    let broken = FinishReason::Other("incomplete".into());
    for finish in [FinishReason::ContentFilter, broken] {
        let quiet = || ended(finish.clone());
        let script = vec![work("read_file"), quiet(), quiet(), quiet(), answer()];
        let ran = ran(&[], Some(turn()), script, NATIVE).await?;
        assert!(
            matches!(ran.outcome, RunOutcome::Failed { .. }),
            "{finish:?}"
        );
    }
    Ok(())
}

// TEST: CORE-E-082
/// A text-protocol server is known to lose answers: its silence proves nothing, also after work.
#[tokio::test]
async fn core_e_082_a_text_protocol_route_fails_as_before() -> TestResult {
    let call = "```tqa_call\n{\"name\":\"read_file\",\"arguments\":{\"path\":\"a\"}}\n```\n";
    let call = reply(vec![
        StreamChunk::TextDelta(call.into()),
        StreamChunk::Finish(FinishReason::Stop),
    ]);
    let script = vec![call, silent(), silent(), silent(), silent(), answer()];
    let ran = ran(&[], Some(turn()), script, (false, false)).await?;
    assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
    // The route asks once more for an answer it takes for swallowed, which costs no try (CORE-U-065).
    assert_eq!(ran.asked.len(), 5);
    Ok(())
}

// TEST: CORE-E-082
/// Two server errors used up the tries, so the agent was never asked in words: one empty answer isn't silence yet.
#[tokio::test]
async fn core_e_082_silence_counts_only_once_it_was_asked_about() -> TestResult {
    let script = vec![work("read_file"), http(500), http(500), silent(), answer()];
    let ran = ran(&[], Some(turn()), script, NATIVE).await?;
    assert!(failed(&ran), "{:?} {:?}", ran.outcome, ran.asked);
    Ok(())
}

const NOTICE: &str = "[The last reply was empty.";

// TEST: CORE-E-083
/// The second try isn't the first once more: it ends with the notice, and text or a call after it is an answer like any other.
#[tokio::test]
async fn core_e_083_the_second_try_says_what_was_missing() -> TestResult {
    let later = vec![work("read_file"), silent(), work("read_file"), answer()];
    for (script, second) in [(vec![silent(), answer()], 1), (later, 2)] {
        let ran = ran(&[], Some(turn()), script, NATIVE).await?;
        assert_eq!(ran.outcome, RunOutcome::Completed);
        let noticed =
            |(role, text): &(Role, String)| *role == Role::User && text.starts_with(NOTICE);
        let at: Vec<usize> = (0..ran.asked.len())
            .filter(|index| noticed(&ran.asked[*index]))
            .collect();
        assert_eq!(at, [second], "{:?}", ran.asked);
    }
    Ok(())
}

// TEST: CORE-E-097
/// A busy server between the empty answers: its waits are none of their tries, and the words asked for stay in the request.
#[tokio::test]
async fn core_e_097_a_busy_server_between_empty_answers_changes_nothing() -> TestResult {
    let busy = || ProviderReply {
        delay: std::time::Duration::ZERO,
        result: Err(LlmError::RateLimited {
            retry_after: None,
            message: None,
            code: None,
        }),
    };
    let script = || vec![busy(), silent(), busy(), busy(), silent(), busy(), silent()];
    // A watcher's run is over at the second empty answer, one that a person waits for only at the third.
    for (turn, requests, empty) in [(watcher(), 5, 1), (turn(), 7, 2)] {
        let ran = ran(&[], Some(turn), script(), NATIVE).await?;
        assert_eq!(ran.asked.len(), requests, "{:?}", ran.retries());
        let asked_again = ran
            .retries()
            .iter()
            .filter(|r| **r == "empty_response")
            .count();
        assert_eq!(asked_again, empty, "{:?}", ran.retries());
        assert_eq!(failed(&ran), requests == 7, "{:?}", ran.outcome);
        assert_eq!(ran.outcome == RunOutcome::Completed, requests == 5);
        let noticed = |(_, text): &(Role, String)| text.starts_with(NOTICE);
        assert!(!ran.asked[..2].iter().any(noticed), "{:?}", ran.asked);
        assert!(ran.asked[2..].iter().all(noticed), "{:?}", ran.asked);
        assert_closed(&ran.frames)?;
    }
    Ok(())
}

// TEST: CORE-E-083
/// A model that copies the notice back has answered nothing, and nobody is shown it.
#[tokio::test]
async fn core_e_083_the_notice_copied_back_is_no_answer() -> TestResult {
    let first = ran(&[], Some(turn()), vec![silent(), answer()], NATIVE).await?;
    let notice = first.asked[1].1.clone();
    assert!(notice.starts_with(NOTICE), "{notice}");
    let copied = reply(vec![
        StreamChunk::TextDelta(notice),
        usage(),
        StreamChunk::Finish(FinishReason::Stop),
    ]);
    let script = vec![work("read_file"), silent(), copied];
    let ran = ran(&[], Some(turn()), script, NATIVE).await?;
    assert_eq!(ran.outcome, RunOutcome::Completed);
    let shown = |event: &Event| matches!(event, Event::TextDelta { .. });
    assert!(!ran.events.iter().any(shown), "{:?}", ran.events);
    Ok(())
}

// TEST: CORE-E-084
/// The turn after a silent run: no empty message of the agent goes to the model, which some providers refuse for good.
#[tokio::test]
async fn core_e_084_the_next_turn_carries_no_empty_message() -> TestResult {
    let script = vec![work("read_file"), silent(), silent()];
    let before = ran(&[], Some(turn()), script, NATIVE).await?;
    assert_eq!(before.outcome, RunOutcome::Completed);
    let mut h = Harness::new(
        vec![answer()],
        registry(&[fake("read_file", true, vec![])?])?,
    )?;
    h.sink_with(MemorySink::new(&before.frames));
    let (provider, clock) = (h.provider.clone(), h.clock.clone());
    let runner = Runner::new(h.deps)?;
    let (cancel, shutdown) = (CancellationToken::new(), CancellationToken::new());
    let next = runner.run(&before.frames, Some(turn()), cancel, shutdown);
    assert_eq!(drive(next, &clock).await??, RunOutcome::Completed);
    let messages = &provider.requests()[0].messages;
    let empty = |message: &&Message| {
        message.role == Role::Assistant
            && message.tool_calls.is_empty()
            && words(message).trim().is_empty()
    };
    assert_eq!(messages.iter().filter(empty).count(), 0);
    let asked = |message: &&Message| words(message).starts_with(NOTICE);
    assert_eq!(messages.iter().filter(asked).count(), 0, "it was settled");
    Ok(())
}

// TEST: CORE-E-084
/// The thinking of an answer without words is kept nowhere. A version before 18.7.1, gone back to, would send it alone in the
/// agent's turn, which the providers that gave it refuse in every later request.
#[tokio::test]
async fn core_e_084_a_silent_answers_thinking_is_not_kept() -> TestResult {
    let state = |id: u32| {
        let item = format!(r#"{{"type":"reasoning","id":"rs_{id}","encrypted_content":"x"}}"#);
        StreamChunk::ReasoningState(item)
    };
    let quiet = |id| {
        let done = StreamChunk::Finish(FinishReason::Stop);
        reply(vec![state(id), usage(), done])
    };
    let worked = reply(vec![
        state(1),
        StreamChunk::ToolCallDelta {
            index: 0,
            id: Some("a".into()),
            name: Some("read_file".into()),
            arguments_delta: r#"{"path":"a"}"#.into(),
        },
        usage(),
        StreamChunk::Finish(FinishReason::ToolCalls),
    ]);
    let script = vec![worked, quiet(2), quiet(3)];
    let ran = ran(&[], Some(turn()), script, NATIVE).await?;
    assert_eq!(ran.outcome, RunOutcome::Completed);
    let kept = |event: &&Event| matches!(event, Event::ReasoningState { .. });
    assert_eq!(
        ran.events.iter().filter(kept).count(),
        1,
        "the call's alone: {:?}",
        ran.events
    );
    Ok(())
}
