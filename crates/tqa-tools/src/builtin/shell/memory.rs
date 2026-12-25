//! Says when the system ended a command's program because the environment ran out of memory (TOOL-U-175). The kernel
//! counts such kills for the whole environment, so a rise during a command may be another program's: the line comes
//! only when the command's own result shows a killed program too.
use std::path::PathBuf;

/// Where a container finds its own memory group; a microVM's root has no such counters.
const GROUP: &str = "/sys/fs/cgroup";

/// The environment's memory counters.
pub(super) struct MemoryGroup(PathBuf);

impl Default for MemoryGroup {
    fn default() -> Self {
        Self(GROUP.into())
    }
}

impl MemoryGroup {
    pub(super) const fn at(directory: PathBuf) -> Self {
        Self(directory)
    }

    /// The programs ended for memory so far; `None` where the system doesn't say.
    pub(super) fn kills(&self) -> Option<u64> {
        std::fs::read_to_string(self.0.join("memory.events"))
            .ok()?
            .lines()
            .find_map(|line| line.strip_prefix("oom_kill "))?
            .trim()
            .parse()
            .ok()
    }

    /// The line for a command that began at `before` kills, printed `text` and ended with `exit` (`None`: by a signal),
    /// when the system ended one of its programs for memory.
    pub(super) fn note(
        &self,
        before: Option<u64>,
        text: &str,
        exit: Option<i32>,
    ) -> Option<String> {
        if self.kills()? <= before? || !shows_a_kill(text, exit) {
            return None;
        }
        let limit = self
            .limit()
            .map_or_else(String::new, |limit| format!(", {limit}"));
        Some(format!(
            "\n[the system ended a program of this command: the environment ran out of its memory{limit}. Writing a very \
             large file quickly does that too, as what isn't on the disk yet counts as memory: write such a file in \
             parts of about 64 MB and sync each to the disk. An administrator can give this environment more memory in \
             Settings > Environments]"
        ))
    }

    /// The memory limit in words; `None` without one.
    fn limit(&self) -> Option<String> {
        const MIB: u64 = 1024 * 1024;
        let text = std::fs::read_to_string(self.0.join("memory.max")).ok()?;
        let mib = text.trim().parse::<u64>().ok()? / MIB;
        Some(if mib.is_multiple_of(1024) {
            format!("{} GiB", mib / 1024)
        } else {
            format!("{mib} MiB")
        })
    }
}

/// Whether a command's result shows a program ended by the kill signal: its own end, or what the shell or another
/// program printed about it.
fn shows_a_kill(text: &str, exit: Option<i32>) -> bool {
    const KILLED: i32 = 128 + 9;
    exit.is_none_or(|code| code == KILLED)
        || ["Killed", "SIGKILL", "signal 9", "signal: 9"]
            .iter()
            .any(|words| text.contains(words))
}
