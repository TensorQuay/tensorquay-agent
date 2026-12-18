//! PROMPT-U-032 (decided on 15 Dec 2026, 18.5.1): the line that tells the agent which model it runs on names only the
//! route's model and name, in one line, in the fewest words that tell it what to answer when asked (about 20 tokens on every call). Nothing else of the route
//! (its address or key) can reach it: the helper takes the two strings alone.
use tqa_prompt::{MODEL_IDENTITY_VERSION, model_identity};

#[test]
fn prompt_u_032_the_line_names_the_model_and_the_route() {
    assert_eq!(MODEL_IDENTITY_VERSION, 1);
    assert_eq!(
        model_identity("vendor-model-7b", "fast"),
        "You run on the model `vendor-model-7b` (route `fast`); if asked which model you are, say so."
    );
}

#[test]
fn prompt_u_032_an_administrators_words_stay_on_one_line() {
    // Route names are the administrator's own words and may hold anything; a line break or other control
    // character becomes a space, so the line stays one line at the end of the system slot.
    let line = model_identity("m\n1", "my\troute\r\nname");
    assert!(!line.chars().any(char::is_control), "{line:?}");
    assert!(line.contains("`m 1`"), "{line}");
    assert!(line.contains("`my route  name`"), "{line}");
}
