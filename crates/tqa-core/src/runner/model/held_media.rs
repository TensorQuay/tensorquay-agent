//! A picture or sound the model's server can't take must not end a task (CORE-U-102). What the agent read goes out with
//! every later request while it is among the latest, so one damaged file made every request fail, in this run and in
//! those after it. A failure of a request that carried such files is therefore asked again without them: first without
//! those of earlier runs, then without any. What works stays so until the run ends or moves to another route, and the
//! model reads which files were left out and why. If the request fails without them too, the failure is the server's.
//!
//! Screenshots of the Desktop are never left out: the runtime makes them itself, so they aren't damaged, and an agent
//! that operates a screen it can't see would act blindly.
use std::collections::BTreeSet;

use tqa_llm::{CompletionRequest, ContentPart, LlmError, Role};
use tqa_types::Event;

use super::provider_reason;
use crate::limits::MODEL_ATTEMPTS;
use crate::runner::session::{Execution, Stop};

/// What the model reads in place of a file that was left out.
pub(super) const LEFT_OUT: &str = "left out, because this model's server failed with it in the request: the file may be \
     damaged. Check or convert it before you read it again";

/// The built-in tool whose screenshots always go out.
const COMPUTER: &str = "computer";

/// Which files go with a request.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Sent {
    /// Every one that has room.
    #[default]
    All,
    /// Those of the run's own message and those read since.
    ThisRun,
    /// None.
    Nothing,
}

/// The files a request carried, screenshots aside.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Carried {
    any: bool,
    /// Some were read before the run's own message.
    earlier: bool,
}

/// What the run's failed requests taught it about its files.
#[derive(Debug, Default)]
pub(in crate::runner) struct HeldMedia {
    sent: Sent,
    /// The route it was learned on: another route's server may take them.
    route: usize,
    /// What the latest request carried.
    pub(super) carried: Carried,
}

impl Execution<'_> {
    fn sent(&self) -> Sent {
        if self.held_media.route == self.active_route {
            self.held_media.sent
        } else {
            Sent::All
        }
    }

    /// Whether the files of the message at `index` are left out; `current` is the place of the run's own message.
    pub(super) fn left_out(&self, index: usize, current: Option<usize>) -> bool {
        match self.sent() {
            Sent::All => false,
            Sent::ThisRun => current.is_none_or(|current| index < current),
            Sent::Nothing => true,
        }
    }

    /// The files in `request`.
    pub(super) fn carried(&self, request: &CompletionRequest, current: Option<usize>) -> Carried {
        let computer = self.runner.names.to_model(COMPUTER);
        let screens: BTreeSet<&str> = request
            .messages
            .iter()
            .flat_map(|message| &message.tool_calls)
            .filter(|call| call.name == computer)
            .map(|call| call.id.as_str())
            .collect();
        let mut carried = Carried::default();
        for (index, message) in request.messages.iter().enumerate() {
            let screen = message.role == Role::Tool
                && message
                    .tool_call_id
                    .as_deref()
                    .is_some_and(|id| screens.contains(id));
            let media = message
                .content
                .iter()
                .any(|part| matches!(part, ContentPart::Image { .. } | ContentPart::Audio { .. }));
            if media && !screen {
                carried.any = true;
                carried.earlier |= current.is_none_or(|current| index < current);
            }
        }
        carried
    }

    /// After a failed attempt whose request carried files: a refusal is asked again at once with fewer of them, and
    /// `true` says so, the attempt given back; a failure that is retried anyway goes its usual way, its next try
    /// without earlier runs' files and its last without any. Each refusal leaves more out, so this ends.
    pub(super) async fn asked_with_fewer(
        &mut self,
        (attempt, local_attempt): (&mut u32, &mut u32),
        error: &LlmError,
    ) -> Result<bool, Stop> {
        let Carried { any, earlier } = self.held_media.carried;
        let refused = refusal(error);
        if !any || !(refused || server_failed(error)) {
            return Ok(false);
        }
        let last = *local_attempt + 1 >= MODEL_ATTEMPTS;
        let sent = match (refused, earlier, last) {
            (true, true, _) | (false, true, false) => Sent::ThisRun,
            (true, false, _) | (false, _, true) => Sent::Nothing,
            (false, false, false) => return Ok(false),
        };
        self.held_media.sent = sent;
        self.held_media.route = self.active_route;
        if !refused {
            return Ok(false);
        }
        self.emit(Event::ProviderRetry {
            attempt: *attempt,
            delay_ms: 0,
            reason: provider_reason(error),
            provider_message: error.provider_message(),
            fallback_problem: None,
        })
        .await?;
        *attempt = super::next_attempt(*attempt)?;
        *local_attempt -= 1;
        Ok(true)
    }
}

/// The server read the request and won't take it as it is; asking the same again changes nothing.
const fn refusal(error: &LlmError) -> bool {
    matches!(
        error,
        LlmError::Http {
            status: 400 | 413 | 415 | 422,
            ..
        } | LlmError::Model { .. }
    )
}

/// The server failed over the request: some answer so to a file they can't decode. A limit, an overload with its own
/// status, and a server that wasn't reached say nothing about the files.
const fn server_failed(error: &LlmError) -> bool {
    matches!(
        error,
        LlmError::Http {
            status: 500 | 502 | 503 | 504,
            ..
        } | LlmError::StreamCut { .. }
            | LlmError::Timeout(tqa_llm::TimeoutKind::FirstByte | tqa_llm::TimeoutKind::Idle)
    )
}
