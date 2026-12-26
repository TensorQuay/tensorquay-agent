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
