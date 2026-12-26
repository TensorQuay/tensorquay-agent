//! A request that the model's server refused for its length (CORE-E-049). The byte estimate undercounts dense text (a list of
//! numbers by three), and the route's true density is read from an answer's usage only (CORE-U-084). A task whose first
//! request is refused has none, so nothing was ever folded and each later message was refused as well. The refusal itself
//! says how dense the request was: by the server's own count, or at least by the window it didn't fit.
use super::{
    provider_reason,
    request::{self, Density},
};
use crate::runner::session::{Execution, Stop};
use std::time::Duration;
use tqa_llm::{LlmError, TooLong};
use tqa_types::{Event, ServerFrame};

/// What a refusal for length taught this run.
#[derive(Debug, Default)]
pub(in crate::runner) struct Refused {
    /// The estimate and the media tokens of the request last sent.
    pub(super) sent: Option<(u64, u64)>,
    learned: Option<Learned>,
    /// The step that was asked once more after such a refusal.
    asked_again: Option<u32>,
}

#[derive(Debug)]
struct Learned {
    density: Density,
    /// The route it was learned on, by its immutable name.
    route: String,
    /// The journal's length then: an answer's usage after it knows better.
    at: usize,
}

impl Execution<'_> {
    /// The density learned from a refusal on this route, until an answer has reported its own count.
    pub(super) fn learned_density(&self, frames: &[ServerFrame]) -> Option<Density> {
        let learned = self.refused.learned.as_ref()?;
        let answered = frames.iter().skip(learned.at).any(|frame| {
            matches!(frame, ServerFrame::Event {
                event: Event::Usage { prompt_tokens, estimated_input: Some(_), estimated_route: Some(route), .. }, ..
            } if *prompt_tokens > 0 && *route == learned.route)
        });
        (learned.route == self.route().name && !answered).then_some(learned.density)
    }

    /// Whether a refusal for length was taken care of: what could be folded was, and the step is asked once more, never a
    /// second time. The next run has learned nothing and does the same.
    pub(super) async fn refused_for_length(
        &mut self,
        step: u32,
        attempt: &mut u32,
        error: &LlmError,
    ) -> Result<bool, Stop> {
        let Some(refusal) = error.too_long() else {
            return Ok(false);
        };
        self.learn_from(refusal).await?;
        if self.refused.asked_again == Some(step) || !self.compact_if_needed(*attempt).await? {
            return Ok(false);
        }
        self.refused.asked_again = Some(step);
        self.retry_after(Duration::ZERO, attempt, provider_reason(error), error)
            .await?;
        Ok(true)
    }

    /// Takes in a refusal for length: how dense the request was, so that the next measure sees it, and what the person is told
    /// if the step can't be asked again.
    async fn learn_from(&mut self, refusal: TooLong) -> Result<(), Stop> {
        let window = request::window_capacity(self)?;
        let (estimated, media) = self.refused.sent.unwrap_or_default();
        // A number no larger than the window is the server's limit, not its count.
        let counted = refusal.largest.filter(|count| *count > u64::from(window));
        let real = counted.unwrap_or_else(|| u64::from(window) + 1);
        let density = Density::new(real.saturating_sub(media), estimated)
            .max(request::count(self, &self.frames).await?.density());
        self.too_long = Some(tqa_types::TooLong {
            // Never more than the text can have: a count beyond that is no count.
            tokens: counted.map(|count| count.min(density.apply(estimated).saturating_add(media))),
            window: self.route().context_window.unwrap_or(window),
        });
        self.refused.learned = Some(Learned {
            density,
            route: self.route().name.clone(),
            at: self.frames.len(),
        });
        Ok(())
    }
}
