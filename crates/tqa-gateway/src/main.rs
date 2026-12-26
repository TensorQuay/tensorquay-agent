//! Gateway process entry point with JSON tracing and owned graceful shutdown.

use std::{path::PathBuf, time::Duration};
use tokio_util::sync::CancellationToken;
use tqa_gateway::{Gateway, GatewayConfig, GatewayError, GatewaySecrets, InvalidReason};

#[tokio::main]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => report(&error),
    }
}

/// Prints a failure as one `tqa-gateway: <reason>` line (the reason never repeats a configured value); a configuration
/// error exits 2, anything else 1. `check` reports the same way, so start-up and a check agree line for line.
fn report(error: &GatewayError) -> std::process::ExitCode {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "tqa-gateway: {}", said(error));
    std::process::ExitCode::from(if error.is_configuration() { 2 } else { 1 })
}

/// The failure in words for whoever ran the command.
fn said(error: &GatewayError) -> String {
    match error {
        GatewayError::Invalid {
            field: "new_password",
            reason: InvalidReason::PasswordWeak,
        } => WEAK_PASSWORD.to_owned(),
        other => other.to_string(),
    }
}

/// `reset-password`'s refusal of a password that breaks the rules of a person's own change (`auth::policy`).
const WEAK_PASSWORD: &str = "the new password is too weak, and nothing was changed: use at least 12 characters, \
                             without the account's email in it, and not a common password";

/// The commands run by hand or from a script, whose standard output is their answer (`reset-link`'s is the link alone).
const COMMANDS: [&str; 5] = [
    "healthcheck",
    "check",
    "reset-password",
    "reset-link",
    "rotate-host-ca",
];

/// Whether the log lines go to standard error: for a command, so they never mix with its answer. The server keeps them
/// on standard output, where the installation's log collection reads them.
fn logs_to_stderr(first: Option<&std::ffi::OsStr>) -> bool {
    first
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|first| COMMANDS.contains(&first))
}

fn start_logging(to_stderr: bool) -> Result<(), GatewayError> {
    use tracing_subscriber::fmt::writer::BoxMakeWriter;
    let writer = if to_stderr {
        BoxMakeWriter::new(std::io::stderr)
    } else {
        BoxMakeWriter::new(std::io::stdout)
    };
    tracing_subscriber::fmt()
        .json()
        .with_writer(writer)
        .with_env_filter(tqa_gateway::logging::filter(
            std::env::var(tqa_gateway::logging::VARIABLE)
                .ok()
                .as_deref(),
        )?)
        .try_init()
        .map_err(|_| GatewayError::Configuration("logging initialization failed"))
}

async fn run() -> Result<(), GatewayError> {
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next();
    start_logging(logs_to_stderr(first.as_deref()))?;
    if first.as_deref() == Some(std::ffi::OsStr::new("healthcheck")) {
        let address = arguments
            .next()
            .and_then(|value| value.into_string().ok())
            .and_then(|value| value.parse::<std::net::SocketAddr>().ok())
            .ok_or(GatewayError::Configuration(
                "healthcheck requires a socket address",
            ))?;
        if arguments.next().is_some() {
            return Err(GatewayError::Configuration(
                "unexpected healthcheck argument",
            ));
        }
        return healthcheck(address).await;
    }
    if first.as_deref() == Some(std::ffi::OsStr::new("check")) {
        return check(arguments).await;
    }
    if first.as_deref() == Some(std::ffi::OsStr::new("reset-password")) {
        let (email, path) = email_and_path(
            arguments,
            "reset-password requires the account's email",
            "unexpected reset-password argument",
        )?;
        return reset_password(&path, &email).await;
    }
    if first.as_deref() == Some(std::ffi::OsStr::new("reset-link")) {
        let (email, path) = email_and_path(
            arguments,
            "reset-link requires the account's email",
            "unexpected reset-link argument",
        )?;
        return reset_link(&path, &email).await;
    }
    if first.as_deref() == Some(std::ffi::OsStr::new("rotate-host-ca")) {
        let (now, paths): (Vec<_>, Vec<_>) =
            arguments.partition(|argument| argument.as_os_str() == std::ffi::OsStr::new("--now"));
        let ([] | [_]) = paths.as_slice() else {
            return Err(GatewayError::Configuration(
                "unexpected rotate-host-ca argument",
            ));
        };
        let path = paths
            .into_iter()
            .next()
            .map_or_else(|| PathBuf::from("gateway.toml"), PathBuf::from);
        return rotate_host_ca(&path, !now.is_empty()).await;
    }
    let path = first.map_or_else(|| PathBuf::from("gateway.toml"), PathBuf::from);
    if arguments.next().is_some() {
        return Err(GatewayError::Configuration(
            "expected one gateway configuration path",
        ));
    }
    serve(path).await
}

/// The `<email> [gateway.toml]` arguments of `reset-password` and `reset-link`, each command with its own refusals.
fn email_and_path(
    mut arguments: impl Iterator<Item = std::ffi::OsString>,
    missing: &'static str,
    unexpected: &'static str,
) -> Result<(String, PathBuf), GatewayError> {
    let email = arguments
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or(GatewayError::Configuration(missing))?;
    let path = arguments
        .next()
        .map_or_else(|| PathBuf::from("gateway.toml"), PathBuf::from);
    if arguments.next().is_some() {
        return Err(GatewayError::Configuration(unexpected));
    }
    Ok((email, path))
}

/// `tqa-gateway reset-password <email> [gateway.toml]`: the new password is the first line of standard input (never an
/// argument, which the process list and the shell's history would keep); the person's sessions end.
async fn reset_password(path: &std::path::Path, email: &str) -> Result<(), GatewayError> {
    use std::io::{BufRead as _, Write as _};
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|_| {
        GatewayError::Configuration("reset-password reads the new password from standard input")
    })?;
    let password = line.trim_end_matches(['\n', '\r']).to_owned();
    if password.is_empty() {
        return Err(GatewayError::Configuration(
            "reset-password reads the new password from standard input",
        ));
    }
    let cancel = CancellationToken::new();
    let config = GatewayConfig::read(path, &cancel).await?;
    let email = tqa_gateway::reset_password(
        &config,
        &GatewaySecrets::from_env()?,
        email,
        secrecy::SecretString::from(password),
        &cancel,
    )
    .await?;
    let _ = writeln!(
        std::io::stdout(),
        "password reset for {email}; their sessions have ended"
    );
    Ok(())
}

/// `tqa-gateway reset-link <email> [gateway.toml]` (ADR-0043): prints a one-time reset link for the account, on the
/// public origin, and nothing else on standard output; the person opens it and chooses a new password. For an address it
/// can't make one for, an `administrator: <email>` line on standard error for each administrator who can sign in.
async fn reset_link(path: &std::path::Path, email: &str) -> Result<(), GatewayError> {
    use secrecy::ExposeSecret as _;
    use std::io::Write as _;
    let cancel = CancellationToken::new();
    let config = GatewayConfig::read(path, &cancel).await?;
    let secrets = GatewaySecrets::from_env()?;
    let made = match tqa_gateway::reset_link(&config, &secrets, email, &cancel).await {
        Ok(made) => made,
        Err(error @ (GatewayError::UserNotFound | GatewayError::Conflict("account_disabled"))) => {
            for admin in tqa_gateway::active_admins(&config, &secrets, &cancel).await? {
                let _ = writeln!(std::io::stderr(), "administrator: {admin}");
            }
            return Err(error);
        }
        Err(error) => return Err(error),
    };
    let _ = writeln!(std::io::stdout(), "{}", made.link.expose_secret());
    Ok(())
}

/// `tqa-gateway rotate-host-ca [--now] [gateway.toml]`: a new install CA for host keys in `[host_keys] ca_directory`
/// (ADR-0037 §6), read at the gateway's next start; the previous one serves the sandboxes made before that start. While
/// an older one is still kept, only with `--now`.
async fn rotate_host_ca(path: &std::path::Path, forget_older: bool) -> Result<(), GatewayError> {
    use std::io::Write as _;
    let config = GatewayConfig::read(path, &CancellationToken::new()).await?;
    let directory = config.host_ca_directory();
    // A gateway that starts at this moment holds the files no longer than this.
    let wait = std::time::Duration::from_secs(10);
    let now = time::OffsetDateTime::now_utc();
    let did = match tqa_gateway::rotate_host_ca(directory, now, forget_older, wait).await? {
        tqa_gateway::Rotated::New => "host keys CA rotated",
        tqa_gateway::Rotated::Finished => {
            "the earlier rotation had stopped part-way and is finished now"
        }
    };
    let _ = writeln!(
        std::io::stdout(),
        "{did}; it takes effect at the gateway's next start"
    );
    Ok(())
}

async fn serve(path: PathBuf) -> Result<(), GatewayError> {
    let cancel = CancellationToken::new();
    let config = GatewayConfig::read(&path, &cancel).await?;
    // Settings that still work but should change, as `tqa-gateway check` names them.
    for warning in config.warnings() {
        tracing::warn!("{warning}");
    }
    let address = config.listen();
    let metrics_address = config.metrics_listen();
    let egress_address = config.egress_listen();
    // One listener for the stop, from before the start to the end (GW-I-512): in its container the gateway is
    // process 1, and a SIGTERM nobody listens for is ignored there until the grace period's SIGKILL. Made once, so a
    // stop between the start and serving is kept for the second wait, not swallowed by a handler of the first.
    let stop = shutdown_signal();
    tokio::pin!(stop);
    let connecting = Gateway::connect(config, GatewaySecrets::from_env()?, cancel.clone());
    tokio::pin!(connecting);
    let gateway = tokio::select! {
        gateway = &mut connecting => gateway?,
        signal = &mut stop => {
            signal?;
            // A stop someone asked for ends as a stop does once it serves: no error.
            tracing::info!("stopped during the start");
            cancel.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(10), &mut connecting).await;
            return Ok(());
        }
    };
    let listener = bind(address).await?;
    let metrics = if let Some(address) = metrics_address {
        Some(bind(address).await?)
    } else {
        None
    };
    let egress = if let Some(address) = egress_address {
        Some(bind(address).await?)
    } else {
        None
    };
    let proxy = async {
        match egress {
            Some(listener) => {
                gateway
                    .serve_egress(listener, std::sync::Arc::new(tqa_gateway::SystemResolver))
                    .await
            }
            None => Ok(()),
        }
    };
    let serving = async {
        if let Some(metrics) = metrics {
            tokio::try_join!(gateway.serve(listener), async {
                axum::serve(
                    tqa_gateway::nodelay_listener(metrics),
                    gateway.metrics_router(),
                )
                .with_graceful_shutdown(cancel.cancelled_owned())
                .await
                .map_err(GatewayError::from)
            })
            .map(|_| ())
        } else {
            gateway.serve(listener).await
        }
    };
    let serving = async { tokio::try_join!(serving, proxy).map(|_| ()) };
    tokio::pin!(serving);
    let result = tokio::select! {
        result = &mut serving => result,
        signal = &mut stop => {
            signal?;
            gateway.cancel();
            tokio::time::timeout(Duration::from_secs(10), &mut serving).await.map_err(|_| GatewayError::Timeout)?
        }
    };
    gateway.shutdown().await?;
    result
}

/// `tqa-gateway check <path>`: start-up's own read and validation of a gateway file, and nothing else (no database, no
/// container engine). Prints one `configuration ok` line, after a `warning` line on stderr for each setting that still
/// works but should change; a failure is reported as start-up reports it.
async fn check(
    mut arguments: impl Iterator<Item = std::ffi::OsString>,
) -> Result<(), GatewayError> {
    use std::io::Write;
    let (Some(path), None) = (arguments.next(), arguments.next()) else {
        return Err(GatewayError::Configuration(
            "check requires exactly one gateway configuration path",
        ));
    };
    let path = PathBuf::from(path);
    let config = GatewayConfig::read(&path, &CancellationToken::new()).await?;
    // Settings that still work but should change are named, as start-up logs them; the file is still ok.
    for warning in config.warnings() {
        let _ = writeln!(std::io::stderr(), "tqa-gateway: warning: {warning}");
    }
    let _ = writeln!(std::io::stdout(), "configuration ok: {}", path.display());
    Ok(())
}

async fn healthcheck(address: std::net::SocketAddr) -> Result<(), GatewayError> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| GatewayError::Io)?;
    let response = client
        .get(format!("http://{address}/healthz"))
        .send()
        .await
        .map_err(|_| GatewayError::Io)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(GatewayError::Io);
    }
    Ok(())
}

async fn shutdown_signal() -> Result<(), GatewayError> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! { result=tokio::signal::ctrl_c()=>result?, _=terminate.recv()=>() }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await.map_err(GatewayError::from)
    }
}

async fn bind(address: std::net::SocketAddr) -> Result<tokio::net::TcpListener, GatewayError> {
    tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::TcpListener::bind(address),
    )
    .await
    .map_err(|_| GatewayError::Timeout)?
    .map_err(GatewayError::from)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use tqa_gateway::{GatewayError, InvalidReason};

    // TEST: GW-U-304
    #[test]
    fn a_refused_password_is_said_in_words() {
        let weak = GatewayError::Invalid {
            field: "new_password",
            reason: InvalidReason::PasswordWeak,
        };
        assert_eq!(
            super::said(&weak),
            "the new password is too weak, and nothing was changed: use at least 12 characters, without the \
             account's email in it, and not a common password"
        );
        for other in [
            GatewayError::UserNotFound,
            GatewayError::Invalid {
                field: "email",
                reason: InvalidReason::ValueInvalid,
            },
        ] {
            assert_eq!(super::said(&other), other.to_string());
        }
    }

    // TEST: GW-I-434
    #[test]
    fn the_commands_log_to_stderr_and_the_server_to_stdout() {
        for command in super::COMMANDS {
            assert!(
                super::logs_to_stderr(Some(OsStr::new(command))),
                "{command}"
            );
        }
        for server in [
            None,
            Some("gateway.toml"),
            Some("/etc/tqa/gateway.toml"),
            Some("reset-links"),
        ] {
            assert!(!super::logs_to_stderr(server.map(OsStr::new)), "{server:?}");
        }
    }
}
