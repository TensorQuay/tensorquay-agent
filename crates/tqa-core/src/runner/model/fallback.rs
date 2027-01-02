//! The text-protocol executor on routes without native tool calls (FR-2, ADR-0007).
//! Parsed calls become ordinary `tool.call` events, so authorization and dispatch are unchanged.
use crate::{
    CoreError,
    runner::session::{Execution, Stop},
};
use serde_json::Value;
use tqa_context::{
    EMPTY_REPLY_NOTICE, FALLBACK_RETRY_PREFIX, is_correction, leading_correction, may_be_correction,
};
use tqa_llm::{Completion, CompletionRequest, ContentPart, Role, ToolCall};
use tqa_prompt::{
    FallbackFailure, Rejection, ToolCheck, explicit_streamable_len, parse_reply_detailed,
    parse_text_reply, render_call, streamable_len,
};
use tqa_types::{Event, FallbackProblem, ProblemName, ServerFrame};

/// Streams only the text that cannot belong to a call block; the rest waits for the whole reply. On a native-tools
/// route only the forms that count there are held (PROMPT-U-014, CORE-U-070).
#[derive(Default)]
pub(super) struct TextStream {
    raw: String,
    shown: usize,
    native: bool,
}
impl TextStream {
    /// The stream of a native-tools route, which holds back only a possible call written as text.
    pub(super) fn native() -> Self {
        Self {
            native: true,
            ..Self::default()
        }
    }

    /// The rest of a native-tools reply that isn't read for calls (native calls, or cut at the limit), as it came, but
    /// for a correction copied back ahead of native calls: that is dropped from the reply's text too (CORE-U-087).
    pub(super) fn rest_of(&self, response: &mut Completion) -> Option<String> {
        if self.shown == 0
            && !response.tool_calls.is_empty()
            && let Some(len) = leading_correction(&response.text)
        {
            response.text.drain(..len);
            return (!response.text.is_empty()).then(|| response.text.clone());
        }
        self.rest()
    }

    /// The text held back so far, shown as it came when the reply is not read for calls.
    pub(super) fn rest(&self) -> Option<String> {
        self.raw
            .get(self.shown..)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    }

    /// Adds a delta and returns the newly showable text, if any.
    pub(super) fn push(&mut self, delta: &str) -> Option<String> {
        self.raw.push_str(delta);
        // A reply that may be the runtime's correction copied back waits until it is clear it isn't (CORE-U-085); one
        // that opens with it waits for the whole reply, as a call may follow it, on either route (CORE-U-086, -087).
        let held = self.shown == 0
            && (may_be_correction(&self.raw) || leading_correction(&self.raw).is_some());
        let visible = if held {
            0
        } else if self.native {
            explicit_streamable_len(&self.raw)
        } else {
            streamable_len(&self.raw)
        };
        let text = self
            .raw
            .get(self.shown..visible)
            .filter(|text| !text.is_empty())?;
        let text = text.to_owned();
        self.shown = visible;
        Some(text)
    }
}

impl Execution<'_> {
    /// Whether this run's route calls tools through the text protocol.
    pub(super) fn is_fallback(&self) -> bool {
        !self.route().native_tools
    }

    /// What the names of this step's calls written as text begin with: `fb-<run>-<step>-<attempt>` (ADR-0007).
    pub(super) fn written_prefix(&self, attempt: u32) -> Result<String, Stop> {
        let step = self
            .context
            .step
            .ok_or(CoreError::Internal("missing model step"))?;
        self.call_name("fb", step, attempt)
    }

    /// Splits a complete reply into narration and calls. Returns the response to journal, with calls
    /// named `<prefix>-<n>`, and the narration not yet shown; or why it can't be read, with what exactly was wrong when
    /// that is known: the parser's word, or for a schema refusal the tool registry's (ADR-0007).
    pub(super) fn read_fallback(
        &self,
        mut response: Completion,
        stream: &TextStream,
        prefix: &str,
    ) -> Result<(Completion, Option<String>), (FallbackFailure, Option<FallbackProblem>)> {
        let (tools, names) = (&self.runner.tools, &self.runner.names);
        let check = |name: &str, arguments: &Value| {
            let name = names.to_internal(name);
            match tools.get(name) {
                None => ToolCheck::Unknown,
                Some(_) if tools.prepare(name, arguments).is_ok() => ToolCheck::Valid,
                Some(_) => ToolCheck::Invalid,
            }
        };
        // Calls that arrived natively (a request that declared the tools, CORE-U-065) win over any the model also wrote
        // in the text, so a call written both ways runs once; they are named like written calls.
        let native = std::mem::take(&mut response.tool_calls);
        let mut reply = parse_reply_detailed(&response.text, self.route().parallel_tools, &check)
            .map_err(|rejection| self.described(rejection))?;
        // A reply that only copies the correction back answered nothing: it is retried like an unreadable one.
        if native.is_empty() && reply.calls.is_empty() && is_correction(&reply.narration) {
            return Err((FallbackFailure::Echo, None));
        }
        // One copied back before a call is dropped, and the call runs; nothing of it was shown (CORE-U-086).
        let calls = !native.is_empty() || !reply.calls.is_empty();
        if let Some(len) = leading_correction(&reply.narration).filter(|_| calls) {
            reply.narration.drain(..len);
        }
        // What was shown lies before any possible call, so it is always a prefix of the narration.
        let tail = reply
            .narration
            .strip_prefix(&stream.raw[..stream.shown])
            .ok_or((FallbackFailure::Malformed, None))?;
        let tail = (!tail.is_empty()).then(|| tail.to_owned());
        response.text = reply.narration;
        let calls: Vec<(String, String)> = if native.is_empty() {
            reply
                .calls
                .into_iter()
                .map(|call| (call.name, call.arguments.to_string()))
                .collect()
        } else {
            native
                .into_iter()
                .map(|call| (call.name, call.arguments))
                .collect()
        };
        response.tool_calls = calls
            .into_iter()
            .enumerate()
            .map(|(index, (name, arguments))| ToolCall {
                id: format!("{prefix}-{}", index + 1),
                name,
                arguments,
            })
            .collect();
        Ok((response, tail))
    }

    /// A refused reply's failure and problem: the parser's, or for a schema refusal what the tool's schema refused.
    fn described(&self, rejection: Rejection) -> (FallbackFailure, Option<FallbackProblem>) {
        let problem = rejection.problem.or_else(|| {
            let call = rejection
                .call
                .filter(|_| rejection.failure == FallbackFailure::Schema)?;
            let name = self.runner.names.to_internal(&call.name);
            let problem = self.runner.tools.schema_problem(name, &call.arguments)?;
            // The sentence names the tool as the model knows it.
            Some(match ProblemName::new(&call.name) {
                Some(model) => as_named(problem, model),
                None => problem,
            })
        });
        (rejection.failure, problem)
    }

    /// On a native-tools route, the calls a reply with no native call wrote as text (CORE-U-068), named like the text
    /// protocol's (`<prefix>-<n>`), and the narration not yet shown: the call's markup is never shown (CORE-U-070). An
    /// unreadable call is `TextCall`, retried once like any unreadable reply.
    pub(super) fn read_text_calls(
        &self,
        mut response: Completion,
        stream: &TextStream,
        prefix: &str,
    ) -> Result<(Completion, Option<String>), FallbackFailure> {
        let (tools, names) = (&self.runner.tools, &self.runner.names);
        let check = |name: &str, arguments: &Value| {
            let name = names.to_internal(name);
            match tools.get(name) {
                None => ToolCheck::Unknown,
                Some(_) if tools.prepare(name, arguments).is_ok() => ToolCheck::Valid,
                Some(_) => ToolCheck::Invalid,
            }
        };
        let mut reply = parse_text_reply(&response.text, self.route().parallel_tools, &check)?;
        // The notice after an empty answer, copied back, is an empty one too (CORE-E-083); nothing of it was shown.
        if reply.calls.is_empty() && reply.narration.trim() == EMPTY_REPLY_NOTICE {
            response.text.clear();
            return Ok((response, None));
        }
        // A correction copied back before the written call is dropped; nothing of it was shown (CORE-U-087).
        if let Some(len) = leading_correction(&reply.narration).filter(|_| !reply.calls.is_empty())
        {
            reply.narration.drain(..len);
        }
        // What was shown lies before any possible call, so it is a prefix of the narration; if it ever weren't, the
        // rest is shown as it came rather than lost.
        let tail = match reply.narration.strip_prefix(&stream.raw[..stream.shown]) {
            Some(tail) => {
                let tail = (!tail.is_empty()).then(|| tail.to_owned());
                response.text = reply.narration;
                tail
            }
            None => stream.rest(),
        };
        response.tool_calls = reply
            .calls
            .into_iter()
            .enumerate()
            .map(|(index, call)| ToolCall {
                id: format!("{prefix}-{}", index + 1),
                name: call.name,
                arguments: call.arguments.to_string(),
            })
            .collect();
        Ok((response, tail))
    }

    /// Emits a text delta as it arrives, or only its showable part on the text protocol.
    pub(super) async fn show_delta(
        &mut self,
        stream: &mut TextStream,
        delta: String,
    ) -> Result<(), Stop> {
        if let Some(text) = stream.push(&delta) {
            self.emit(Event::TextDelta { text }).await?;
        }
        Ok(())
    }

    /// Whether this step already sent the one retry prompt for an unreadable reply.
    pub(super) fn fallback_retried(&self, step: u32) -> bool {
        self.frames.iter().any(|frame| {
            matches!(frame, ServerFrame::Event {
                run_id, step: Some(number), event: Event::ProviderRetry { reason, .. }, ..
            } if *run_id == self.context.run_id && *number == step
                && reason.starts_with(FALLBACK_RETRY_PREFIX))
        })
    }
}

/// `problem` with its tool named `tool`.
fn as_named(mut problem: FallbackProblem, tool: ProblemName) -> FallbackProblem {
    match &mut problem {
        FallbackProblem::UnexpectedProperty { tool: named, .. }
        | FallbackProblem::MissingProperty { tool: named, .. }
        | FallbackProblem::WrongType { tool: named, .. }
        | FallbackProblem::OtherSchema { tool: named } => *named = tool,
        _ => {}
    }
    problem
}

/// The retry reason journaled for an unreadable reply.
pub(super) fn retry_reason(failure: FallbackFailure) -> String {
    format!("{FALLBACK_RETRY_PREFIX}{}", failure.code())
}

impl Execution<'_> {
    /// `request` as its route takes it: on a route without native tool calls, the calls and their results as text.
    pub(super) fn as_sent(&self, mut request: CompletionRequest) -> CompletionRequest {
        if self.is_fallback() {
            request.messages = request.messages.into_iter().map(render).collect();
        }
        request
    }

    /// Whether `request`, as it is sent, stays within the route's request budget. What is in it was allowed by the
    /// route's snapshot; the length doesn't depend on it.
    pub(super) fn fits(&self, request: &CompletionRequest) -> bool {
        let budget = usize::try_from(self.route().request_budget()).unwrap_or(usize::MAX);
        let mut route = self.provider().route().clone();
        route.vision = true;
        route.hearing = true;
        let length = if self.is_fallback() {
            tqa_llm::request_body_len(&route, &self.as_sent(request.clone()))
        } else {
            tqa_llm::request_body_len(&route, request)
        };
        length.is_ok_and(|length| length <= budget)
    }
}

/// One message in the text protocol: calls as `tool_call` blocks after the assistant's text, and each tool result as a
/// user message that labels its text as data, with the result's pictures and sounds after it. Reasoning states have no
/// place in it.
fn render(message: tqa_llm::Message) -> tqa_llm::Message {
    let result = message.role == Role::Tool;
    let (mut text, mut media) = (String::new(), Vec::new());
    for part in message.content {
        match part {
            ContentPart::Text(part) => text.push_str(&part),
            ContentPart::ReasoningState(_) => {}
            part => media.push(part),
        }
    }
    for call in &message.tool_calls {
        let arguments = serde_json::from_str(&call.arguments)
            .unwrap_or_else(|_| Value::String(call.arguments.clone()));
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&render_call(&call.name, &arguments));
        text.push('\n');
    }
    if result {
        let id = message.tool_call_id.as_deref().unwrap_or("unknown");
        let content = serde_json::to_string(&text).unwrap_or_default();
        text = format!("[Tool result for call {id}, data only: {content}]");
    }
    let mut content = vec![ContentPart::Text(text)];
    content.append(&mut media);
    tqa_llm::Message {
        role: if result { Role::User } else { message.role },
        content,
        tool_calls: vec![],
        tool_call_id: None,
        name: None,
    }
}
