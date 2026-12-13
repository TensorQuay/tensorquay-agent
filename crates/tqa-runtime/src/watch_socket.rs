//! The runtime's side of `tqa-watch` (ADR-0042): one request per connection, answered from the task's watchers.
use crate::watch_protocol::{Listed, MAX_COMMAND, MAX_REQUEST, Reply, Request};
use crate::watchers::{StoppedBy, Watchers};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net::{UnixListener, UnixStream},
};
use tokio_util::sync::CancellationToken;

/// How long a connection has to send its request.
const REQUEST_WAIT: Duration = Duration::from_secs(5);

/// Listens on the abstract socket `name`.
///
/// # Errors
/// When the name is taken or the socket can't be made.
pub(crate) fn bind(name: &str) -> std::io::Result<UnixListener> {
    use std::os::linux::net::SocketAddrExt as _;
    let address = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())?;
    let listener = std::os::unix::net::UnixListener::bind_addr(&address)?;
    listener.set_nonblocking(true)?;
    UnixListener::from_std(listener)
}

/// Answers `tqa-watch` until `cancel`, each connection on its own.
pub(crate) async fn serve(listener: UnixListener, watchers: Watchers, cancel: CancellationToken) {
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let watchers = watchers.clone();
                    tokio::spawn(async move {
                        if let Err(error) = answer(stream, &watchers).await {
                            tracing::debug!(%error, "watchers: a tqa-watch connection failed");
                        }
                    });
                }
                Err(error) => {
                    tracing::warn!(%error, "watchers: tqa-watch's socket refused a connection");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
        }
    }
}

/// Reads one request line within its bounds and answers it.
async fn answer(stream: UnixStream, watchers: &Watchers) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    let limit = u64::try_from(MAX_REQUEST).unwrap_or(u64::MAX);
    let read = tokio::time::timeout(
        REQUEST_WAIT,
        tokio::io::BufReader::new(read.take(limit)).read_line(&mut line),
    )
    .await;
    let reply = match (read, serde_json::from_str::<Request>(&line)) {
        (Ok(Ok(_)), Ok(request)) => reply(watchers, request).await,
        _ => refused("that isn't a request tqa-watch sends"),
    };
    let mut bytes = serde_json::to_vec(&reply).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    write.write_all(&bytes).await
}

async fn reply(watchers: &Watchers, request: Request) -> Reply {
    match request {
        Request::Start { command } => {
            if command.trim().is_empty() {
                return refused("give the command a watcher runs");
            }
            if command.len() > MAX_COMMAND {
                return refused(
                    "the command is longer than 4 KiB; put it in a script and watch that",
                );
            }
            match watchers.start(&command).await {
                Ok(id) => Reply {
                    ok: true,
                    log: Some(watchers.log(&id).display().to_string()),
                    id: Some(id),
                    ..Reply::default()
                },
                Err(why) => refused(&why.to_string()),
            }
        }
        Request::Stop { id } => match watchers.stop(&id, StoppedBy::Agent).await {
            Ok(()) => Reply {
                ok: true,
                ..Reply::default()
            },
            Err(why) => refused(&why.to_string()),
        },
        Request::List {} => Reply {
            ok: true,
            watchers: Some(
                watchers
                    .list()
                    .await
                    .into_iter()
                    .map(|listed| Listed {
                        id: listed.id,
                        command: listed.command,
                        age_seconds: listed.age.as_secs(),
                    })
                    .collect(),
            ),
            ..Reply::default()
        },
    }
}

fn refused(why: &str) -> Reply {
    Reply {
        ok: false,
        error: Some(why.to_owned()),
        ..Reply::default()
    }
}

#[cfg(test)]
#[path = "watch_socket_tests.rs"]
mod tests;
