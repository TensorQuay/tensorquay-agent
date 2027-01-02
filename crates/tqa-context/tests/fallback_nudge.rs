//! CORE-U-022: the retry prompt after an unreadable text-protocol reply is derived from the journal. CTX-U-046: so is the
//! notice after an empty one.
#[allow(
    dead_code,
    reason = "This suite uses only the frame builder from the shared vocabulary."
)]
#[path = "support/history.rs"]
mod support;
use std::error::Error;
use support::frames;
use tqa_context::{Role, project};
use tqa_types::Event;

fn history(reason: &str) -> Result<Vec<Event>, Box<dyn Error>> {
    Ok(vec![
        Event::MessageUser {
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
            text: "task".into(),
            attachments: vec![],
        },
        Event::RunStarted {
            run_id: "r".parse()?,
        },
        Event::StepStarted {
            step: 1,
            attempt: 1,
        },
        Event::TextDelta {
            text: "partial".into(),
        },
        Event::ProviderRetry {
            provider_code: None,
            attempt: 1,
            delay_ms: 0,
            reason: reason.into(),
            provider_message: None,
            fallback_problem: None,
        },
        Event::StepStarted {
            step: 1,
            attempt: 2,
        },
    ])
}

#[test]
fn core_u_022_a_fallback_retry_adds_one_fixed_nudge_after_the_task() -> Result<(), Box<dyn Error>> {
    let messages = project(&frames(history("fallback_parse: unknown_tool")?))?;
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].text, "task");
    assert_eq!(messages[1].role, Role::User);
    assert_eq!(
        messages[1].text,
        "[The last reply could not be read as a tool call: it names a tool that does not exist. \
         Reply again with each call in its own tqa_call block.]"
    );
    // The journal alone reproduces it, so a resumed attempt sends the same nudge.
    let replay: Vec<tqa_types::ServerFrame> = serde_json::from_slice(&serde_json::to_vec(
        &frames(history("fallback_parse: unknown_tool")?),
    )?)?;
    assert_eq!(project(&replay)?, messages);
    Ok(())
}

#[test]
fn core_u_022_every_reason_has_fixed_text_and_other_retries_add_nothing()
-> Result<(), Box<dyn Error>> {
    for (code, phrase) in [
        ("malformed", "the tqa_call block is not valid JSON"),
        ("unknown_tool", "it names a tool that does not exist"),
        ("arguments", "its arguments are not a JSON object"),
        ("schema", "its arguments do not match the tool's schema"),
        ("too_many", "this model route accepts one call per reply"),
        ("something_else", "the reply was not in the expected format"),
    ] {
        let messages = project(&frames(history(&format!("fallback_parse: {code}"))?))?;
        assert!(messages[1].text.contains(phrase), "{code}");
    }
    for reason in ["http_error 503", "fallback"] {
        assert_eq!(project(&frames(history(reason)?))?.len(), 1, "{reason}");
    }
    Ok(())
}

const NOTICE: &str = "[The last reply was empty. If you are done, say so in one short sentence; otherwise go on with the next \
                      step.]";

/// The second attempt of `history`'s step, ended with `words` and no call.
fn answered(words: &str) -> Result<Vec<Event>, Box<dyn Error>> {
    let mut events = history("empty_response")?;
    if !words.is_empty() {
        events.push(Event::TextDelta { text: words.into() });
    }
    events.push(Event::ModelCompleted {
        step: 1,
        attempt: 2,
        finish_reason: tqa_types::FinishReason::Stop,
    });
    events.push(Event::StepCompleted {
        step: 1,
        duration_ms: 1,
    });
    Ok(events)
}

fn texts(events: &[Event]) -> Result<Vec<String>, Box<dyn Error>> {
    let messages = project(&frames(events.to_vec()))?;
    Ok(messages.into_iter().map(|message| message.text).collect())
}

// TEST: CTX-U-046
/// An empty answer's retry, as every journal has it, tells the next attempt so; an answer leaves the notice where it stood,
/// so a provider's cache holds; silence leaves nothing, nor does a run that ended on it.
#[test]
fn ctx_u_046_an_empty_answer_is_asked_about_until_it_is_settled() -> Result<(), Box<dyn Error>> {
    assert_eq!(texts(&history("empty_response")?)?, ["task", NOTICE]);
    assert_eq!(texts(&answered("Done.")?)?, ["task", NOTICE, "Done."]);
    assert_eq!(texts(&answered("")?)?, ["task"]);
    assert_eq!(texts(&answered(" \n")?)?, ["task"]);
    // Thinking alone is silence too: a provider refuses it without the answer it belongs to.
    let mut thinking = answered("")?;
    thinking.insert(
        thinking.len() - 2,
        Event::ReasoningDelta {
            text: "Nothing new.".into(),
        },
    );
    assert_eq!(texts(&thinking)?, ["task"]);
    let mut failed = history("empty_response")?;
    failed.push(Event::RunCancelled {
        run_id: "r".parse()?,
        cause: None,
    });
    assert_eq!(texts(&failed)?, ["task"]);
    Ok(())
}

// TEST: CTX-U-046
/// The notice copied back is recognised as the runtime's own, whole, at a reply's start and while it arrives.
#[test]
fn ctx_u_046_the_notice_is_known_when_it_is_copied_back() {
    assert!(tqa_context::is_correction(NOTICE));
    assert!(tqa_context::may_be_correction(&NOTICE[..30]));
    let answer = format!("{NOTICE} Done.");
    assert_eq!(
        tqa_context::leading_correction(&answer),
        Some(NOTICE.len() + 1)
    );
    assert!(!tqa_context::is_correction("[The last reply was empty.]"));
}
