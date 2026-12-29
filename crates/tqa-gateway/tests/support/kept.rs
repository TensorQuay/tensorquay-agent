//! A web part that ends its kept connections, as Node does with an idle one, for the page proxy's tests.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};

/// What a connection does with the requests it gets.
#[derive(Clone, Copy)]
pub enum Kept {
    /// Answers them all.
    Open,
    /// Answers the first and ends without a word when the second one is there.
    EndsAtTheSecond,
    /// The same, with a reset.
    ResetsAtTheSecond,
    /// Answers the first, and the second one with what isn't HTTP.
    NonsenseAtTheSecond,
    /// Answers the first; nothing ever answers after that, on whatever connection.
    NothingAfterTheFirst,
    /// Ends without a word at the first.
    EndsAtTheFirst,
    /// Answers, and ends when it has been idle for so long, whatever comes at that moment.
    Idle(Duration),
}

type Asked = Arc<Mutex<Vec<(usize, String)>>>;

pub struct Upstream {
    pub origin: String,
    asked: Asked,
    server: JoinHandle<()>,
}
impl Upstream {
    pub async fn start(kept: Kept) -> std::io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let origin = format!("http://{}", listener.local_addr()?);
        let asked = Asked::default();
        let seen = asked.clone();
        let server = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            let mut number = 0;
            while let Ok((stream, _)) = listener.accept().await {
                number += 1;
                connections.spawn(serve(stream, number, kept, seen.clone()));
            }
        });
        Ok(Self {
            origin,
            asked,
            server,
        })
    }

    pub fn config(&self) -> String {
        format!("[web]\nupstream='{}'", self.origin)
    }

    /// The requests that arrived: each one's connection, counted from one, and its first line.
    pub fn asked(&self) -> Vec<(usize, String)> {
        locked(&self.asked).clone()
    }
}
impl Drop for Upstream {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn locked(asked: &Asked) -> MutexGuard<'_, Vec<(usize, String)>> {
    asked.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn serve(mut stream: TcpStream, number: usize, kept: Kept, asked: Asked) {
    // A new connection has time for its first request.
    let mut idle = Duration::from_mins(1);
    let mut turn = 0;
    while let Ok(Some(line)) = tokio::time::timeout(idle, head(&mut stream)).await {
        turn += 1;
        let earlier = {
            let mut asked = locked(&asked);
            asked.push((number, line.clone()));
            asked.len() - 1
        };
        match kept {
            Kept::EndsAtTheFirst => return,
            Kept::EndsAtTheSecond if turn == 2 => return,
            Kept::ResetsAtTheSecond if turn == 2 => {
                let _ = socket2::SockRef::from(&stream).set_linger(Some(Duration::ZERO));
                return;
            }
            Kept::NothingAfterTheFirst if earlier > 0 => return,
            Kept::NonsenseAtTheSecond if turn == 2 => {
                let _ = stream.write_all(b"nonsense\r\n\r\n").await;
                return;
            }
            Kept::Idle(end) => idle = end,
            _ => {}
        }
        let body = if line.starts_with("HEAD ") {
            ""
        } else {
            "page"
        };
        let answer = format!("HTTP/1.1 200 OK\r\ncontent-length: 4\r\n\r\n{body}");
        if stream.write_all(answer.as_bytes()).await.is_err() {
            return;
        }
    }
}

/// The first line of the next request, once its head is complete; none at the connection's end.
async fn head(stream: &mut TcpStream) -> Option<String> {
    let mut read = Vec::new();
    while !read.ends_with(b"\r\n\r\n") {
        read.push(stream.read_u8().await.ok()?);
    }
    let text = String::from_utf8_lossy(&read);
    text.lines().next().map(str::to_owned)
}
