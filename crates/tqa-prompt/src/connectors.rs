//! What a run says of the connectors it can't use (GW-I-484).

/// The connectors out, each by its name and its reason's code ([`words`]); nothing when all work. Said at the prompt's
/// end, so it costs a provider's prompt cache only when it changes.
#[must_use]
pub fn connectors_out<'a>(out: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let named: Vec<String> = out
        .into_iter()
        .map(|(name, reason)| format!("{name} ({})", words(reason)))
        .collect();
    if named.is_empty() {
        return String::new();
    }
    format!(
        "Connectors that can't be used in this run: {}. They are tried again with the person's next message. When the task \
         needs one, say so and stop there: don't look for another way to reach it, and don't make a stand-in for it.\n",
        named.join(", ")
    )
}

/// The reason in words, and who can change it. A code this version doesn't know is one the person can only wait out.
fn words(reason: &str) -> &'static str {
    match reason {
        "connector_credential_missing" => {
            "the person hasn't added their key yet; they add it on the Keys page"
        }
        "connector_credential_rejected" => {
            "it refused the person's key; they check or replace it on the Keys page"
        }
        "secret_unavailable" => "an administrator hasn't set up its key",
        "not_found" | "connector_not_allowed" => "it isn't available to this task",
        _ => "it could not be reached",
    }
}
