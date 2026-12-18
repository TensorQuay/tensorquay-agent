//! The line that tells the agent which model it runs on (CORE-U-098, PROMPT-U-032; decided on 15 Dec 2026).
//! Without it nothing names the model, and a model asked which it is guesses, sometimes another vendor's.

/// The line's version; a change to its words needs a new version.
pub const MODEL_IDENTITY_VERSION: u32 = 1;

/// The line naming the called route's model and name, as the administrator wrote them, and nothing else of the
/// route. A control character in either becomes a space, so the line stays one line at the end of the system slot.
#[must_use]
pub fn model_identity(model: &str, route: &str) -> String {
    format!(
        "You run on the model `{}` (route `{}`); if asked which model you are, say so.",
        one_line(model),
        one_line(route)
    )
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}
