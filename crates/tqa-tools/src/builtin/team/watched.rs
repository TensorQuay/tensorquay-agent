//! What a lead that watches reads of a helper on its files (ADR-0042 section 5): while a watcher runs, the lead keeps its
//! files past its turn's end, so the helper can't start by itself (TOOL-U-176).
use serde_json::Value;

/// Why helper `name` doesn't start, and the lead's ways out, from an answer's or a hint's `watchers`; `None` when none
/// runs, or when nothing says so.
pub(super) fn waits(name: &str, said: &Value) -> Option<String> {
    let ids: Vec<&str> = said["watchers"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let first = ids.first()?;
    let (watchers, run, done, stop) = if ids.len() == 1 {
        (format!("watcher {first}"), "runs", "watcher's", "it")
    } else {
        (
            format!("watchers {}", ids.join(", ")),
            "run",
            "watchers'",
            "each",
        )
    };
    // The way that keeps the watcher comes first: a person had a reason for it, and it runs until it is stopped.
    Some(format!(
        "Helper {name} can't start while your {watchers} {run}: a watching task keeps its files, also after its turn \
         ends. Stop {name} with stop_member and start a helper under a new role word with workspace own_copy; or, if \
         the {done} work is done, stop {stop} (tqa-watch --stop {first}) and end your turn."
    ))
}

/// A watcher's specific recovery instructions take precedence over a queue description.
pub(super) fn at_start(name: &str, answer: &Value) -> Option<String> {
    let member = &answer["member"];
    waits(name, answer).or_else(|| {
        if member["state"] == "queued" {
            Some(format!("{name} {}", wait_words(member)?))
        } else {
            None
        }
    })
}

/// Only known reasons become text. Older and unknown answers retain the original wording.
pub(super) fn queued(name: &str, member: &Value) -> String {
    let words = wait_words(member).unwrap_or("is queued: it starts when a slot frees.");
    format!("{name} {words}")
}

fn wait_words(member: &Value) -> Option<&'static str> {
    match member["reason"].as_str()? {
        "desktop_sessions" => Some("is queued: waiting for a free Desktop."),
        // Another task of its person may hold a helper's own copy: then ending the lead's turn frees nothing.
        "workspace" if member["workspace"] == "my_files" => {
            Some("is queued: waiting for its turn on your files.")
        }
        "workspace" => Some(
            "is queued: waiting for its turn on the files it works on. If those are yours, it starts once your turn ends.",
        ),
        "own_sandbox" => Some(
            "is starting: another idle environment of the same person closes first to make room.",
        ),
        "own_limit" => Some("is queued: waiting for one of this person's tasks to finish."),
        "slot" => Some("is queued: waiting for a free slot."),
        "starting" => Some("is starting."),
        "environment_build" => {
            Some("is queued: its environment is being prepared; it starts by itself.")
        }
        _ => None,
    }
}
