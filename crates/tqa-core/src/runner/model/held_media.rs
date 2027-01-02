//! A picture or sound the model's server can't take must not end a task (CORE-U-102). What the agent read goes out with
//! every later request while it is among the latest, so one damaged file made every request fail, in this run and in
//! those after it. A failure of a request that carried such files is therefore asked again without them: first without
//! those of earlier runs, then without any. The files of a failed request, and only those, stay out until the run ends
//! or moves to another route; the model reads which they are and why. One it reads again, or a converted copy, is a new
//! file and goes out. If the request fails without them too, the failure is the server's.
//!
//! Screenshots of the Desktop are never left out: the runtime makes them itself, so they aren't damaged, and an agent
//! that operates a screen it can't see would act blindly.
use std::collections::{BTreeMap, BTreeSet};

use tqa_llm::{CompletionRequest, ContentPart, LlmError, Message, Role, ToolCall};
use tqa_types::Event;

use super::provider_reason;
use crate::limits::MODEL_ATTEMPTS;
use crate::runner::session::{Execution, Stop};

/// What the model reads in place of a file that was left out.
pub(super) const LEFT_OUT: &str = "left out, because this model's server failed with it in the request: the file may be \
     damaged, or the server had a short failure. Read it once more; if it is left out again, convert it first";

/// The built-in tool whose screenshots always go out.
const COMPUTER: &str = "computer";

/// Whose files these are.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Holder {
    /// The run's own message, with all that is attached to it.
    Message,
    /// One reading of a file: the call that read it, its arguments, and how many equal calls came before it, since a
    /// server may give the calls of two steps the same identifier. A compaction moves messages, so a place in the
    /// history names nothing.
    Reading(String, String, usize),
}

/// The files a request carried, screenshots aside.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Carried {
    /// Those read before the run's own message.
    earlier: BTreeSet<Holder>,
    /// The message's own and those read since.
    this_run: BTreeSet<Holder>,
}

/// What the run's failed requests taught it about its files.
#[derive(Debug, Default)]
pub(in crate::runner) struct HeldMedia {
    left_out: BTreeSet<Holder>,
    /// The route it was learned on: another route's server may take them.
    route: usize,
    /// What the latest request carried.
    pub(super) carried: Carried,
}

impl HeldMedia {
    /// Whether the latest request's files may be why the server failed: then it is asked with fewer of them.
    pub(super) fn may_be_why(&self, error: &LlmError) -> bool {
        server_failed(error) && self.carried != Carried::default()
    }
}

/// The call a tool result answers.
struct Reading<'a> {
    call: &'a ToolCall,
    /// Results of equal calls before this one.
    before: usize,
}

impl Reading<'_> {
    fn holder(&self) -> Holder {
        Holder::Reading(
            self.call.id.clone(),
            self.call.arguments.clone(),
            self.before,
        )
    }
}

/// The call each tool result in `request` answers, by the result's place. An identifier used again names the latest call
/// before the result.
fn readings(request: &CompletionRequest) -> BTreeMap<usize, Reading<'_>> {
    let mut calls: BTreeMap<&str, &ToolCall> = BTreeMap::new();
    let mut seen: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut results = BTreeMap::new();
    for (index, message) in request.messages.iter().enumerate() {
        for call in &message.tool_calls {
            calls.insert(&call.id, call);
        }
        if message.role == Role::Tool
            && let Some(call) = message.tool_call_id.as_deref().and_then(|id| calls.get(id))
        {
            let count = seen.entry((&call.id, &call.arguments)).or_default();
            results.insert(
                index,
                Reading {
                    call,
                    before: *count,
                },
            );
            *count += 1;
        }
    }
    results
}

/// The results of `tool` in `request`, in order: each one's place and the call it answers.
pub(super) fn calls_answered<'a>(
    request: &'a CompletionRequest,
    tool: &str,
) -> Vec<(usize, &'a ToolCall)> {
    readings(request)
        .into_iter()
        .filter(|(_, reading)| reading.call.name == tool)
        .map(|(index, reading)| (index, reading.call))
        .collect()
}

/// The path each result of `tool` in `request` is about, by the result's place.
pub(super) fn paths_read(request: &CompletionRequest, tool: &str) -> BTreeMap<usize, String> {
    calls_answered(request, tool)
        .into_iter()
        .filter_map(|(index, call)| {
            let arguments: serde_json::Value = serde_json::from_str(&call.arguments).ok()?;
            Some((index, arguments["path"].as_str()?.to_owned()))
        })
        .collect()
}

fn carries_media(message: &Message) -> bool {
    message
        .content
        .iter()
        .any(|part| matches!(part, ContentPart::Image { .. } | ContentPart::Audio { .. }))
}

impl Execution<'_> {
    fn learned(&self) -> Option<&BTreeSet<Holder>> {
        let held = &self.held_media;
        (held.route == self.active_route && !held.left_out.is_empty()).then_some(&held.left_out)
    }

    /// Whether what is attached to the run's own message is left out.
    pub(super) fn message_left_out(&self) -> bool {
        self.learned()
            .is_some_and(|left_out| left_out.contains(&Holder::Message))
    }

    /// The places of the tool results in `request` whose files are left out.
    pub(super) fn results_left_out(&self, request: &CompletionRequest) -> BTreeSet<usize> {
        let Some(left_out) = self.learned() else {
            return BTreeSet::new();
        };
        readings(request)
            .into_iter()
            .filter(|(_, reading)| left_out.contains(&reading.holder()))
            .map(|(index, _)| index)
            .collect()
    }

    /// The files in `request`; `current` is the place of the run's own message.
    pub(super) fn carried(&self, request: &CompletionRequest, current: Option<usize>) -> Carried {
        let computer = self.runner.names.to_model(COMPUTER);
        let readings = readings(request);
        let mut carried = Carried::default();
        for (index, message) in request.messages.iter().enumerate() {
            if !carries_media(message) {
                continue;
            }
            let holder = match readings.get(&index) {
                Some(reading) if reading.call.name == computer => continue,
                Some(reading) => reading.holder(),
                None => Holder::Message,
            };
            if current.is_none_or(|current| index < current) {
                carried.earlier.insert(holder);
            } else {
                carried.this_run.insert(holder);
            }
        }
        carried
    }

    /// After a failed attempt whose request carried files: a refusal is asked again at once with fewer of them, and
    /// `true` says so, the attempt given back; a failure that is retried anyway goes its usual way, its next try
    /// without earlier runs' files and its last without any. Each refusal leaves more out, so a step ends.
    pub(super) async fn asked_with_fewer(
        &mut self,
        (attempt, local_attempt): (&mut u32, &mut u32),
        error: &LlmError,
    ) -> Result<bool, Stop> {
        let refused = refusal(error);
        if !(refused || server_failed(error)) {
            return Ok(false);
        }
        let Carried { earlier, this_run } = std::mem::take(&mut self.held_media.carried);
        let last = *local_attempt + 1 >= MODEL_ATTEMPTS;
        let left_out = match (refused, last) {
            (true, _) if earlier.is_empty() => this_run,
            (true, _) | (false, false) => earlier,
            (false, true) => earlier.into_iter().chain(this_run).collect(),
        };
        if left_out.is_empty() {
            return Ok(false);
        }
        if self.held_media.route != self.active_route {
            self.held_media.left_out.clear();
            self.held_media.route = self.active_route;
        }
        self.held_media.left_out.extend(left_out);
        if !refused {
            return Ok(false);
        }
        self.emit(Event::ProviderRetry {
            attempt: *attempt,
            delay_ms: 0,
            reason: provider_reason(error),
            provider_message: error.provider_message(),
            provider_code: error.provider_code(),
            fallback_problem: None,
        })
        .await?;
        *attempt = super::next_attempt(*attempt)?;
        *local_attempt -= 1;
        Ok(true)
    }
}

/// The server read the request and won't take it as it is; asking the same again changes nothing. A conversation too
/// long for the model isn't the files' doing and keeps its own way and words.
fn refusal(error: &LlmError) -> bool {
    match error {
        LlmError::Http {
            status: 400 | 413 | 415 | 422,
            ..
        }
        | LlmError::Model { .. } => error.too_long().is_none(),
        _ => false,
    }
}

/// The server failed over the request: some answer so to a file they can't decode. A limit, an overload with its own
/// status, and a server that wasn't reached say nothing about the files.
const fn server_failed(error: &LlmError) -> bool {
    matches!(
        error,
        LlmError::Http {
            status: 500 | 502 | 503 | 504,
            ..
        } | LlmError::ServerFailed { .. }
            | LlmError::StreamCut { .. }
            | LlmError::Timeout(tqa_llm::TimeoutKind::FirstByte | tqa_llm::TimeoutKind::Idle)
    )
}
