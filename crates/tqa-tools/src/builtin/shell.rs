//! Sandbox-local shell execution with an owned process group.
pub(crate) mod background;
mod capture;
pub(crate) mod group;
mod memory;
use super::{arguments, file_io, specification};
use crate::{StoppedOutput, Tool, ToolContext, ToolError, ToolLimits, ToolOutput, ToolSpec};
use async_trait::async_trait;
use capture::Capture;
use group::ProcessGroup;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command};

/// The loopback names and addresses a command's proxy variables leave out (TOOL-U-060); the sandbox's environment
/// lists the same (`tqa-sandbox` `docker/config.rs`, SBX-U-018).
const LOOPBACK_BYPASS: &str = "localhost,127.0.0.1,::1";

/// Runs a foreground shell; the surrounding sandbox enforces filesystem isolation.
pub struct Shell {
    spec: ToolSpec,
    proxy: Option<crate::ProxyEndpoint>,
    host_keys: crate::HostKeyEnv,
    ca_bundle: Option<std::path::PathBuf>,
    /// A Desktop session: screen input is the computer tool's (TOOL-U-064).
    desktop: bool,
    /// Whether the system ended a program for memory is read here (TOOL-U-175).
    memory: memory::MemoryGroup,
}
impl Shell {
    /// Constructs the builtin shell schema.
    #[must_use]
    pub fn new() -> Self {
        Self {
            proxy: None,
            host_keys: crate::HostKeyEnv::default(),
            ca_bundle: None,
            desktop: false,
            memory: memory::MemoryGroup::default(),
            spec: ToolSpec {
                // A success may have changed files: a repeated failure counts afresh after it (CORE-E-041).
                changes_workspace: true,
                ..specification(
                    "shell",
                    &description(&ToolLimits::RECOMMENDED),
                    json!({
                        "type":"object","required":["command","cwd","timeout_ms"],"additionalProperties":false,
                        "properties":{"command":{"type":"string"},"cwd":{"type":["string","null"]},"timeout_ms":{"type":["integer","null"],"minimum":1}}
                    }),
                    false,
                )
            },
        }
    }
    /// Supplies the validated gateway proxy to children without inheriting ambient proxy values.
    /// The endpoint carries no credential; the gateway host itself bypasses the proxy.
    #[must_use]
    pub fn with_proxy(mut self, proxy: crate::ProxyEndpoint) -> Self {
        self.proxy = Some(proxy);
        self
    }
    /// Points every command's TLS clients at `bundle`, the image's roots plus the install CA (ADR-0037 §6).
    #[must_use]
    pub fn with_ca_bundle(mut self, bundle: std::path::PathBuf) -> Self {
        self.ca_bundle = Some(bundle);
        self
    }
    /// On a Desktop session (ADR-0039): the description and results point screen input to the computer tool
    /// (TOOL-U-064).
    #[must_use]
    pub fn with_desktop(mut self) -> Self {
        self.desktop = true;
        self.spec.description = format!(
            "{} On this desktop, open applications from here if you like, but act on the screen with the computer \
             tool: input sent from the shell isn't checked, counted or shown to the person.",
            self.spec.description
        );
        self
    }
    /// Reads the environment's memory counters in `directory`, not in the container's own place.
    #[must_use]
    pub fn with_memory_group(mut self, directory: std::path::PathBuf) -> Self {
        self.memory = memory::MemoryGroup::at(directory);
        self
    }
    /// Gives every command the run's host keys (ADR-0037 §3): each key's variable and git's settings for it.
    #[must_use]
    pub fn with_host_keys(mut self, grants: &[tqa_types::HostKeyGrant]) -> Self {
        self.host_keys = crate::HostKeyEnv::new(grants);
        self
    }
}
/// The variables that point Python (`ssl`, `requests`, pip), Node, curl and git at a CA bundle.
pub const CA_BUNDLE_VARIABLES: [&str; 6] = [
    "SSL_CERT_FILE",
    "REQUESTS_CA_BUNDLE",
    "PIP_CERT",
    "NODE_EXTRA_CA_CERTS",
    "CURL_CA_BUNDLE",
    "GIT_SSL_CAINFO",
];
/// wget knows no variable for a bundle, only one for its settings (`SYSTEM_WGETRC`): a file of this name beside the bundle
/// names it.
pub const WGET_SETTINGS_FILE: &str = "wgetrc";
/// Points the programs that `command` starts at the CA `bundle`.
fn trust(command: &mut tokio::process::Command, bundle: &std::path::Path) {
    for name in CA_BUNDLE_VARIABLES {
        command.env(name, bundle);
    }
    let settings = bundle.with_file_name(WGET_SETTINGS_FILE);
    if settings.is_file() {
        command.env("SYSTEM_WGETRC", settings);
    }
}
impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    command: String,
    cwd: Option<String>,
    timeout_ms: Option<u64>,
}
#[async_trait]
impl Tool for Shell {
    // Its schema is strict-valid: optional properties are nullable, and null means absent (TOOL-U-034).
    fn null_means_absent(&self) -> bool {
        true
    }
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    async fn call(&self, args: Value, cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        cx.check()?;
        let args: Args = arguments(args)?;
        if args.timeout_ms == Some(0) {
            return Err(ToolError::invalid(
                "/timeout_ms",
                "timeout must be positive",
            ));
        }
        let workspace = cx.workspace.clone();
        let cwd = args.cwd.unwrap_or_else(|| ".".into());
        let cwd = file_io::run(cx, move |_| {
            let path = workspace.resolve(&cwd)?;
            if !path.is_dir() {
                return Err(ToolError::PathInvalid("cwd must be a directory".into()));
            }
            Ok(path)
        })
        .await?;
        let limit = Limit::new(args.timeout_ms, &cx.limits);
        let timeout = limit.timeout;
        if cx.clock.now().checked_add(timeout).is_none() {
            return Err(ToolError::invalid("/timeout_ms", "deadline overflow"));
        }
        let screen_input = self.desktop && names_screen_input(&args.command);
        // Looked up on the PATH the child gets (environment() passes the runtime's), as a direct start would.
        let mut command =
            crate::process_score::tool_command("sh", std::env::var_os("PATH").as_deref())?;
        command
            .arg("-c")
            .arg(args.command)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .process_group(0);
        environment(&mut command, cx).await?;
        // On a Desktop, applications opened from here reach its display and its session bus, as the description says:
        // the runtime has both from the desktop's init, and the reaper leaves an application connected to the display
        // running (ADR-0039 §1 and §10; TOOL-U-141). Other shells never get them.
        if self.desktop {
            for name in DESKTOP_VARIABLES {
                if let Some(value) = std::env::var_os(name) {
                    command.env(name, value);
                }
            }
        }
        // The run's keys and git's settings, the repository-safety ones first (ADR-0035 §1, ADR-0037 §7).
        command.envs(self.host_keys.variables());
        if let Some(bundle) = &self.ca_bundle {
            trust(&mut command, bundle);
        }
        if let Some(proxy) = &self.proxy {
            proxy_variables(&mut command, proxy);
        }
        cx.check()?;
        let kills = self.memory.kills();
        let mut group = ProcessGroup::spawn(&mut command)?;
        let result = tokio::select! {
            biased;
            () = cx.cancel.cancelled() => Err(ToolError::Cancelled),
            result = collect(&mut group, cx.limits.shell_output_bytes, limit.reached(cx), &limit) => result,
        };
        let mut output = outcome(result, group.finish(cx.sleeper.as_ref()).await)?;
        if let Some(note) = self.memory.note(kills, &output.text, output.exit_code) {
            output.text.push_str(&note);
        }
        if screen_input {
            output.text.push_str(SCREEN_INPUT_NOTE);
        }
        Ok(output)
    }
}

/// What a Desktop session's shell result ends with when its command names an X input tool (TOOL-U-064, real-world use
/// before 17.0). A nudge, not a control: the command has run.
const SCREEN_INPUT_NOTE: &str = "\n[the desktop's screen is the computer tool's: input sent from the shell isn't \
                                 checked, counted or shown to the person]";
/// What every command gets from the runtime's own environment; `TZ` is the person's time zone, when it is known
/// (TOOL-U-173).
const BASE_VARIABLES: [&str; 4] = ["PATH", "LANG", "TERM", "TZ"];
/// What a Desktop session's commands get from the runtime's own environment (TOOL-U-141).
const DESKTOP_VARIABLES: [&str; 2] = ["DISPLAY", "DBUS_SESSION_BUS_ADDRESS"];
/// X input tools by name: a whole word of the command (`xdotool.md` and `xdotoolbox` aren't).
const SCREEN_INPUT_TOOLS: [&str; 5] = ["xdotool", "xte", "ydotool", "pyautogui", "XTest"];

fn names_screen_input(command: &str) -> bool {
    command
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-'))
        .filter_map(|word| word.rsplit('/').next())
        .any(|word| SCREEN_INPUT_TOOLS.contains(&word))
}
/// The egress proxy's variables, a watcher's too (ADR-0042).
fn proxy_variables(command: &mut Command, proxy: &crate::ProxyEndpoint) {
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        command.env(name, proxy.as_str());
    }
    // Loopback never goes through the proxy: a task reaches its own local servers (TOOL-U-060, real-world use before
    // 17.0).
    let bypass = format!("{},{LOOPBACK_BYPASS}", proxy.host());
    command.env("NO_PROXY", &bypass);
    command.env("no_proxy", &bypass);
    // Node's fetch and https ignore the variables above unless told (Node 24's env proxy; SBX-C-019).
    command.env("NODE_USE_ENV_PROXY", "1");
}
async fn environment(command: &mut Command, cx: &ToolContext) -> Result<(), ToolError> {
    command.env_clear();
    for name in BASE_VARIABLES
        .into_iter()
        .chain(cx.env_allow.iter().map(String::as_str))
    {
        if name.is_empty() || name.contains(['=', '\0']) {
            return Err(ToolError::invalid("/env_allow", "invalid environment name"));
        }
        if name != "HOME"
            && let Some(value) = std::env::var_os(name)
        {
            command.env(name, value);
        }
    }
    let workspace = cx.workspace.clone();
    let home = super::file_io::run(cx, move |cancel| {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        super::file_io::cancelled(cancel)?;
        let home = workspace.resolve(".tqa/home")?;
        if home != workspace.path().join(".tqa/home") {
            return Err(ToolError::PathInvalid(
                "shell home must not be symlinked".into(),
            ));
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&home)?;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700))?;
        Ok(home)
    })
    .await?;
    command.env("HOME", home);
    Ok(())
}
/// The shell's description: its default and longest time limits, so the model can ask for a slow command's time
/// (the owner's decision of 9 Dec 2026). The runtime registers it with [`ToolLimits::RECOMMENDED`].
fn description(limits: &ToolLimits) -> String {
    format!(
        "Run a command inside the sandbox. It is stopped after {} unless timeout_ms asks for longer, up to {} ({}): \
         give a slow command, such as installing packages or a build, a longer timeout_ms.",
        words(limits.shell_default_timeout.min(limits.shell_timeout)),
        limits.shell_timeout.as_millis(),
        words(limits.shell_timeout)
    )
}

/// A command's time limit: the default without `timeout_ms`, else the time asked for, never past the longest
/// (TOOL-U-006).
struct Limit {
    timeout: Duration,
    asked: bool,
    longest: Duration,
}
impl Limit {
    fn new(timeout_ms: Option<u64>, limits: &ToolLimits) -> Self {
        Self {
            timeout: timeout_ms
                .map_or(limits.shell_default_timeout, Duration::from_millis)
                .min(limits.shell_timeout),
            asked: timeout_ms.is_some(),
            longest: limits.shell_timeout,
        }
    }
    /// Ends at the limit by the context's clock (tests' fake one) or the real one, whichever comes first.
    async fn reached(&self, cx: &ToolContext) {
        tokio::select! {
            () = cx.sleeper.sleep(self.timeout) => {}
            () = tokio::time::sleep(self.timeout) => {}
        }
    }
}

/// What the model reads when a command reached its limit: which limit, how to get more, and what the command
/// printed before it was stopped (the owner's decision of 9 Dec 2026).
fn stopped_notice(
    &Limit {
        timeout,
        asked,
        longest,
    }: &Limit,
    printed: &str,
) -> String {
    let limit = words(timeout);
    let notice = if timeout >= longest {
        format!(
            "the command was stopped after {limit}, the longest a command may run. Split the work into shorter commands."
        )
    } else if asked {
        format!(
            "the command was stopped after {limit}, the timeout_ms it asked for. A command can ask for up to {} ({}).",
            longest.as_millis(),
            words(longest)
        )
    } else {
        format!(
            "the command was stopped after {limit}, the limit when timeout_ms isn't set. A slow command, such as an \
             install or a build, can ask for up to {} ({}) with timeout_ms.",
            longest.as_millis(),
            words(longest)
        )
    };
    if printed.is_empty() {
        format!("{notice} It printed nothing.")
    } else {
        format!("{notice} What it printed before it was stopped:\n{printed}")
    }
}

/// A duration in plain words: whole minutes, else whole seconds, else milliseconds.
fn words(duration: Duration) -> String {
    let millis = duration.as_millis();
    let (count, unit) = if millis.is_multiple_of(60_000) {
        (millis / 60_000, "minute")
    } else if millis.is_multiple_of(1000) {
        (millis / 1000, "second")
    } else {
        return format!("{millis} ms");
    };
    if count == 1 {
        format!("1 {unit}")
    } else {
        format!("{count} {unit}s")
    }
}

/// The command's output once it returns; at its limit while it still runs, what it printed until then, within the
/// output cap, with the limit's notice.
async fn collect(
    group: &mut ProcessGroup,
    max: usize,
    reached: impl Future<Output = ()>,
    limit: &Limit,
) -> Result<ToolOutput, ToolError> {
    tokio::pin!(reached);
    let mut stdout = group
        .child
        .stdout
        .take()
        .ok_or_else(|| ToolError::Io("stdout pipe missing".into()))?;
    let mut stderr = group
        .child
        .stderr
        .take()
        .ok_or_else(|| ToolError::Io("stderr pipe missing".into()))?;
    let (mut out, mut err) = ([0; 8192], [0; 8192]);
    let (mut out_open, mut err_open) = (true, true);
    let mut captured = Capture::new(max);
    let mut status = None;
    let mut deadline = tokio::time::Instant::now();
    let mut background = false;
    while out_open || err_open || status.is_none() {
        tokio::select! {
            result = group.child.wait(), if status.is_none() => {
                status = Some(result?);
                group.reaped = true;
                background = group.has_members()?;
                deadline = tokio::time::Instant::now() + Duration::from_millis(250);
            }
            () = tokio::time::sleep_until(deadline), if status.is_some() => {
                background = true;
                break;
            }
            // Only while it runs: once it has returned, its pipes have their own short wait above.
            () = &mut reached, if status.is_none() => {
                let notice = stopped_notice(limit, &captured.finish());
                return Err(ToolError::CommandTimeout(StoppedOutput::new(notice)));
            }
            result = stdout.read(&mut out), if out_open => {
                let count = result?;
                out_open = count != 0;
                captured.push(&out[..count], false);
            }
            result = stderr.read(&mut err), if err_open => {
                let count = result?;
                err_open = count != 0;
                captured.push(&err[..count], true);
            }
        }
    }
    let mut output = ToolOutput::text(if background {
        captured.finish_with_notice("[background processes were stopped when the command returned]")
    } else {
        captured.finish()
    });
    output.exit_code = status.and_then(|status| status.code());
    Ok(output)
}

fn outcome(
    primary: Result<ToolOutput, ToolError>,
    cleanup: Result<(), ToolError>,
) -> Result<ToolOutput, ToolError> {
    if let Err(error) = &cleanup {
        tracing::warn!(code = error.code(), "process group cleanup failed");
    }
    match primary {
        Err(error) => Err(error),
        Ok(output) => cleanup.map(|()| output),
    }
}

#[cfg(test)]
mod tests;
