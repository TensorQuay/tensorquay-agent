//! One person with everything a page can hold open: their task's events, a channel's events, the task's Desktop screen
//! (looked at in one window, held in another) and a web preview's link; and a colleague with a task and the channel's
//! stream of their own. `gone` lists what a person whose right to look ended can still see or do.
use crate::support::{Fixture, TestResult, call, frame, liveness, runtime::Runtime};
use futures::{SinkExt, StreamExt};
use reqwest::Method;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};
use tqa_gateway::User;
use tqa_types::ConversationId;
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Every open connection ends within this time of losing its right.
pub const WITHIN: Duration = Duration::from_secs(10);
/// How long something that must not come is waited for.
const SETTLE: Duration = Duration::from_secs(1);
const PAGE: &[u8] = b"<!doctype html><html><head></head><body>A preview</body></html>";
const KEY: [u8; 8] = [4, 1, 0, 0, 0, 0, 0, 0x61];
const PASTE: [u8; 10] = [6, 0, 0, 0, 0, 0, 0, 2, b'h', b'i'];
const PICTURE: &[u8] = b"a picture drawn later";

/// What a request signs in with: a header's name and value.
#[derive(Clone)]
pub struct Credential(&'static str, String);

impl Credential {
    pub fn cookie(value: &str) -> Self {
        Self("cookie", value.to_owned())
    }
    pub fn token(value: &str) -> Self {
        Self("authorization", format!("Bearer {value}"))
    }
}

/// An open event stream, read as it comes: its text so far, and whether the gateway ended it.
pub struct Feed {
    path: String,
    seen: Arc<Mutex<(String, bool)>>,
    reader: tokio::task::JoinHandle<()>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// Opens `path` as a page does. The client has no time limit of its own: only the gateway ends the stream.
async fn request(f: &Fixture, path: &str, who: &Credential) -> Result<reqwest::Response> {
    let client = reqwest::Client::builder()
        .connect_timeout(liveness())
        .build()?;
    let request = client
        .get(f.url(path))
        .header("origin", f.origin())
        .header(who.0, &who.1);
    Ok(tokio::time::timeout(liveness(), request.send()).await??)
}

/// Reads `response` into `seen` until it ends.
async fn read(response: reqwest::Response, seen: Arc<Mutex<(String, bool)>>) {
    let mut body = response.bytes_stream();
    while let Some(Ok(chunk)) = body.next().await {
        let Ok(mut seen) = seen.lock() else { return };
        seen.0.push_str(&String::from_utf8_lossy(&chunk));
    }
    if let Ok(mut seen) = seen.lock() {
        seen.1 = true;
    }
}

/// Everything a stream still sends until the gateway ends it.
pub async fn unread(response: reqwest::Response) -> Result<String> {
    let seen = Arc::new(Mutex::new((String::new(), false)));
    tokio::time::timeout(liveness() * 2, read(response, seen.clone()))
        .await
        .map_err(|_| "the stream never ended")?;
    let seen = seen.lock().map_err(|_| "the reader failed")?;
    Ok(seen.0.clone())
}

impl Feed {
    pub async fn open(f: &Fixture, path: String, who: &Credential) -> Result<Self> {
        let response = request(f, &path, who).await?;
        assert_eq!(response.status(), 200, "{path}");
        let seen = Arc::new(Mutex::new((String::new(), false)));
        let kept = seen.clone();
        let reader = tokio::spawn(read(response, kept));
        Ok(Self { path, seen, reader })
    }
    pub async fn task(f: &Fixture, id: &ConversationId, who: &Credential) -> Result<Self> {
        let path = format!("/api/v1/conversations/{id}/events?stream=1&protocol=1");
        Self::open(f, path, who).await
    }
    /// A task's stream read only until `words` have come: what the connection doesn't take waits in the gateway.
    /// [`unread`] reads on.
    pub async fn waiting(
        f: &Fixture,
        id: &ConversationId,
        who: &Credential,
        words: &str,
    ) -> Result<reqwest::Response> {
        let path = format!("/api/v1/conversations/{id}/events?stream=1&protocol=1");
        let mut response = request(f, &path, who).await?;
        assert_eq!(response.status(), 200, "{path}");
        let mut seen = String::new();
        while !seen.contains(words) {
            let chunk = tokio::time::timeout(liveness(), response.chunk()).await??;
            seen.push_str(&String::from_utf8_lossy(&chunk.ok_or("it ended")?));
        }
        Ok(response)
    }
    pub async fn channel(f: &Fixture, id: &str, who: &Credential) -> Result<Self> {
        Self::open(f, format!("/api/v1/channels/{id}/events?stream=1"), who).await
    }
    pub fn saw(&self, words: &str) -> bool {
        self.seen.lock().is_ok_and(|seen| seen.0.contains(words))
    }
    pub fn ended(&self) -> bool {
        self.seen.lock().is_ok_and(|seen| seen.1)
    }
    /// Waits for `words`, which must come.
    pub async fn until(&self, words: &str) -> TestResult {
        tokio::time::timeout(liveness(), async {
            while !self.saw(words) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| format!("{}: {words:?} never came", self.path).into())
    }
    /// What is wrong with this stream once its right to look is gone. The browser opens an ended stream again by
    /// itself, and the answer to that (`refused`) is what tells the page why.
    pub async fn gone(
        &self,
        f: &Fixture,
        name: &str,
        who: &Credential,
        refused: u16,
    ) -> Result<Vec<String>> {
        let mut wrong = Vec::new();
        if self.saw("later") {
            wrong.push(format!(
                "{name}: got what was stored after the time allowed"
            ));
        }
        if !self.ended() {
            wrong.push(format!("{name}: still open"));
        }
        let again = request(f, &self.path, who).await?.status().as_u16();
        if again != refused {
            wrong.push(format!(
                "{name}: opened again it answers {again}, not {refused}"
            ));
        }
        Ok(wrong)
    }
}

/// A viewer's socket and the sandbox's end of it.
pub struct Window {
    pub page: Socket,
    sandbox: Socket,
}

/// What came on a socket until it was quiet for [`SETTLE`]: its bytes, and how it closed.
async fn drained(socket: &mut Socket) -> (Vec<u8>, Option<(u16, String)>) {
    let mut bytes = Vec::new();
    while let Ok(Some(Ok(message))) = tokio::time::timeout(SETTLE, socket.next()).await {
        match message {
            Message::Binary(more) => bytes.extend_from_slice(&more),
            Message::Close(Some(frame)) => {
                return (
                    bytes,
                    Some((u16::from(frame.code), frame.reason.to_string())),
                );
            }
            _ => {}
        }
    }
    (bytes, None)
}

fn holds(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

/// The next message that isn't a ping.
pub async fn next(socket: &mut Socket) -> Result<Message> {
    tokio::time::timeout(liveness(), async {
        loop {
            match socket.next().await.ok_or("the socket ended")?? {
                Message::Ping(_) | Message::Pong(_) => {}
                other => return Ok::<_, Box<dyn std::error::Error>>(other),
            }
        }
    })
    .await?
}

pub async fn holder(socket: &mut Socket, who: &str) -> TestResult {
    let Message::Text(text) = next(socket).await? else {
        return Err("expected a control frame".into());
    };
    let value: Value = serde_json::from_str(&text)?;
    assert_eq!(value["holder"], who, "{value}");
    Ok(())
}

/// Opens the viewer's socket, not yet paired with a sandbox.
pub async fn viewer(f: &Fixture, id: &ConversationId, who: &Credential) -> Result<Socket> {
    let mut request = f
        .url(&format!("/api/v1/conversations/{id}/screen"))
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert(who.0, who.1.parse()?);
    request.headers_mut().insert("origin", f.origin().parse()?);
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}

/// Dials as the task's sandbox does; it pairs with the viewer that waits.
pub async fn dial(f: &Fixture, id: &ConversationId) -> Result<Socket> {
    let token = f.backend.token(id).ok_or("a runtime token")?;
    let mut request = f
        .url("/runtime/screen")
        .replacen("http:", "ws:", 1)
        .into_client_request()?;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {}", token.expose_secret()).parse()?,
    );
    Ok(
        tokio::time::timeout(liveness(), tokio_tungstenite::connect_async(request))
            .await??
            .0,
    )
}

impl Window {
    /// An open screen past its handshake; with `hold`, taken over, and a paste typed in it reaches the sandbox.
    async fn open(f: &Fixture, id: &ConversationId, who: &Credential, hold: bool) -> Result<Self> {
        let mut page = viewer(f, id, who).await?;
        let mut sandbox = dial(f, id).await?;
        holder(&mut page, "none").await?;
        page.send(Message::Binary(b"RFB 003.008\n\x01\x00".to_vec().into()))
            .await?;
        next(&mut sandbox).await?;
        if hold {
            page.send(Message::Text(r#"{"type":"take_over"}"#.into()))
                .await?;
            holder(&mut page, "you").await?;
            page.send(Message::Binary(PASTE.to_vec().into())).await?;
            assert_eq!(
                next(&mut sandbox).await?,
                Message::Binary(PASTE.to_vec().into())
            );
        }
        Ok(Self { page, sandbox })
    }

    /// A key pressed on the page and a picture drawn by the sandbox, after the right to look is gone. Either socket may
    /// be closed by now, as it should be.
    async fn used(&mut self) {
        let _ = self.page.send(Message::Binary(KEY.to_vec().into())).await;
        let _ = self
            .sandbox
            .send(Message::Binary(PICTURE.to_vec().into()))
            .await;
    }

    /// A key pressed on the page reaches the Desktop.
    pub async fn types(&mut self) -> TestResult {
        self.page.send(Message::Binary(KEY.to_vec().into())).await?;
        assert_eq!(
            next(&mut self.sandbox).await?,
            Message::Binary(KEY.to_vec().into())
        );
        Ok(())
    }

    /// Hands the Desktop back: this window only looks at it from here on.
    pub async fn hand_back(&mut self) -> TestResult {
        let text = r#"{"type":"hand_back"}"#;
        self.page.send(Message::Text(text.into())).await?;
        holder(&mut self.page, "none").await
    }

    /// How its page was closed, once it has been.
    pub async fn closed(&mut self) -> Option<(u16, String)> {
        drained(&mut self.page).await.1
    }

    async fn gone(&mut self, name: &str) -> Vec<String> {
        let mut wrong = Vec::new();
        if holds(&drained(&mut self.sandbox).await.0, &KEY) {
            wrong.push(format!("{name}: a key pressed later reached the Desktop"));
        }
        let (bytes, closed) = drained(&mut self.page).await;
        if holds(&bytes, PICTURE) {
            wrong.push(format!("{name}: got a picture drawn later"));
        }
        wrong.extend(not_signed_out(name, closed.as_ref()));
        wrong
    }
}

/// A screen whose person is signed out closes with `4401 unauthorized`, as a refusal's code follows its HTTP status.
fn not_signed_out(name: &str, closed: Option<&(u16, String)>) -> Option<String> {
    (closed != Some(&(4401, "unauthorized".to_owned())))
        .then(|| format!("{name}: closed with {closed:?}, not 4401 unauthorized"))
}

/// The viewer that waited for its sandbox while its right ended: closed like an open one, and never given the screen.
pub async fn never_paired(page: &mut Socket) -> Vec<String> {
    let mut wrong = Vec::new();
    loop {
        match tokio::time::timeout(SETTLE, page.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                wrong.push(format!("the waiting screen was given the Desktop: {text}"));
            }
            Ok(Some(Ok(Message::Close(frame)))) => {
                let closed = frame.map(|frame| (u16::from(frame.code), frame.reason.to_string()));
                wrong.extend(not_signed_out("the waiting screen", closed.as_ref()));
                return wrong;
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(_)) | None) | Err(_) => {
                wrong.extend(not_signed_out("the waiting screen", None));
                return wrong;
            }
        }
    }
}

/// The people and what they work in: Lee, whose right to look ends, Kim, whose doesn't, and an administrator.
pub struct World {
    pub admin: String,
    pub lee: User,
    /// Lee's two browsers.
    pub laptop: Credential,
    pub phone: String,
    pub kim: String,
    pub task: ConversationId,
    pub kims: ConversationId,
    /// Kim's channel, with Lee in it.
    pub channel: String,
    /// The last sequence said.
    said: AtomicU64,
    _runtime: Runtime,
}

pub const LEE: &str = "lee@example.invalid";

/// The raw `cookie` header of a browser's credential, for the calls that change something.
pub fn cookie_of(who: &Credential) -> &str {
    &who.1
}

/// A signed-in call that must succeed.
pub async fn done(
    f: &Fixture,
    cookie: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value> {
    let key = Uuid::now_v7().to_string();
    let (status, answer) = call(f, method, path, cookie, (body, Some(&key))).await?;
    assert!((200..300).contains(&status), "{path}: {status} {answer}");
    Ok(answer)
}

pub async fn world(f: &Fixture) -> Result<World> {
    let (_, admin) = f.admin().await?;
    let (lee, laptop) = f.member(LEE).await?;
    let (_, phone) = f.login(LEE).await?;
    let (kim_user, kim) = f.member("kim@example.invalid").await?;
    let task = f.conversation(lee.id).await?;
    let kims = f.conversation(kim_user.id).await?.id;
    let uploaded =
        crate::files_api::upload(f, &laptop, task.id.as_str(), "index.html", PAGE.to_vec()).await?;
    assert_eq!(uploaded.status(), 201);
    sqlx::query("INSERT INTO templates (name,display_name,image,capabilities,is_default,version,last_set_by) VALUES ('desktop','Desktop',$1,'{shell,browser,desktop}',false,1,'admin') ON CONFLICT (name) DO NOTHING")
        .bind(format!("sha256:{}", "4".repeat(64)))
        .execute(&f.pool)
        .await?;
    sqlx::query("UPDATE conversations SET template='desktop' WHERE id=$1")
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?;
    let runtime = f.runtime(&task).await?;
    let made = json!({"name": "shop", "rule": "majority"});
    let made = done(f, &kim, Method::POST, "/api/v1/channels", Some(made)).await?;
    let channel = made["id"].as_str().ok_or("id")?.to_owned();
    let member = format!("/api/v1/channels/{channel}/members/user/{}", lee.id);
    done(
        f,
        &kim,
        Method::PUT,
        &member,
        Some(json!({"role": "member"})),
    )
    .await?;
    Ok(World {
        admin,
        lee,
        laptop: Credential::cookie(&laptop),
        phone,
        kim,
        task: task.id,
        kims,
        channel,
        said: AtomicU64::new(0),
        _runtime: runtime,
    })
}

impl World {
    /// Sets how long the laptop's session still lasts, in seconds; below 0 it has ended. Lee signed in there first.
    pub async fn laptop_lasts(&self, f: &Fixture, seconds: f64) -> TestResult {
        let aged = sqlx::query(
            "UPDATE sessions SET expires_at=CURRENT_TIMESTAMP+make_interval(secs => $2) \
             WHERE id=(SELECT id FROM sessions WHERE user_id=$1 ORDER BY created_at LIMIT 1)",
        )
        .bind(self.lee.id)
        .bind(seconds)
        .execute(&f.pool)
        .await?;
        assert_eq!(aged.rows_affected(), 1);
        Ok(())
    }

    /// Something happens everywhere: an event in each task and a post in the channel, all saying `words`.
    pub async fn say(&self, f: &Fixture, sequence: u64, words: &str) -> TestResult {
        self.said.store(sequence, Ordering::Relaxed);
        for id in [&self.task, &self.kims] {
            f.gateway
                .events()
                .append(id, frame(sequence, words))
                .await?;
        }
        let path = format!("/api/v1/channels/{}/messages", self.channel);
        let post = json!({"body": {"type": "text", "text": words}});
        done(f, &self.kim, Method::POST, &path, Some(post)).await?;
        Ok(())
    }
}

/// How often the task's Desktop was handed back so far.
async fn hand_backs(f: &Fixture, w: &World) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM screen_notices WHERE conversation_id=$1 AND kind='screen.handed_back'",
    )
    .bind(Uuid::parse_str(w.task.as_str())?)
    .fetch_one(&f.pool)
    .await?)
}

/// Two event streams, a task's and the channel's.
pub struct Feeds {
    pub task: Feed,
    pub channel: Feed,
}

impl Feeds {
    pub async fn open(
        f: &Fixture,
        w: &World,
        task: &ConversationId,
        who: &Credential,
    ) -> Result<Self> {
        Ok(Self {
            task: Feed::task(f, task, who).await?,
            channel: Feed::channel(f, &w.channel, who).await?,
        })
    }
    /// Both get `words` and stay open.
    pub async fn alive(&self, words: &str) -> TestResult {
        for feed in [&self.task, &self.channel] {
            feed.until(words).await?;
            assert!(!feed.ended(), "{}: ended", feed.path);
        }
        Ok(())
    }
}

/// Everything Lee has open with one credential, one Desktop screen held where asked.
pub struct Open {
    who: Credential,
    feeds: Feeds,
    watching: Window,
    pub holding: Option<Window>,
    link: String,
    /// Hand-backs so far, before any cause.
    handed_back: i64,
}

impl Open {
    /// Opens it all as `who`, a Desktop held among it, and shows that all of it works: both streams bring an event, the
    /// held screen takes a paste and the link opens the page.
    pub async fn all(f: &Fixture, w: &World, who: &Credential) -> Result<Self> {
        Self::with(f, w, who, true).await
    }

    /// The same with nothing held: time that runs out ends all of this, and never a held Desktop.
    pub async fn looking(f: &Fixture, w: &World, who: &Credential) -> Result<Self> {
        Self::with(f, w, who, false).await
    }

    async fn with(f: &Fixture, w: &World, who: &Credential, hold: bool) -> Result<Self> {
        let feeds = Feeds::open(f, w, &w.task, who).await?;
        let watching = Window::open(f, &w.task, who, false).await?;
        let holding = if hold {
            Some(Window::open(f, &w.task, who, true).await?)
        } else {
            None
        };
        let path = format!("/api/v1/conversations/{}/site", w.task);
        let minted: Value = f
            .client
            .post(f.url(&path))
            .header("origin", f.origin())
            .header(who.0, &who.1)
            .json(&json!({"folder": "uploads"}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let link = minted["url"].as_str().ok_or("url")?.to_owned();
        assert_eq!(f.client.get(f.url(&link)).send().await?.status(), 200);
        w.say(f, 1, "before").await?;
        feeds.alive("before").await?;
        Ok(Self {
            who: who.clone(),
            feeds,
            watching,
            holding,
            link,
            handed_back: hand_backs(f, w).await?,
        })
    }

    /// All that isn't a held screen got `words` and is still open.
    pub async fn alive(&mut self, f: &Fixture, w: &World, words: &str) -> TestResult {
        self.handed_back = hand_backs(f, w).await?;
        self.feeds.alive(words).await?;
        assert_eq!(f.client.get(f.url(&self.link)).send().await?.status(), 200);
        let (_, closed) = drained(&mut self.watching.page).await;
        assert_eq!(closed, None, "the watched screen");
        Ok(())
    }

    /// Call it right after the cause. Waits the time allowed, makes something happen everywhere, and fails with
    /// everything Lee can still see or do; `others` must get the event. Hand-backs from before [`Self::alive`] don't count.
    pub async fn must_be_gone(mut self, f: &Fixture, w: &World, others: &[&Feeds]) -> TestResult {
        tokio::time::sleep(WITHIN).await;
        // Read before the test lets go of anything: the gateway itself must have handed the screen back.
        let handed_back = hand_backs(f, w).await? - self.handed_back;
        w.say(f, w.said.load(Ordering::Relaxed) + 1, "later")
            .await?;
        self.watching.used().await;
        if let Some(holding) = &mut self.holding {
            holding.used().await;
        }
        for other in others {
            other.alive("later").await?;
        }
        tokio::time::sleep(SETTLE).await;
        let mut wrong = self
            .feeds
            .task
            .gone(f, "task stream", &self.who, 401)
            .await?;
        wrong.extend(
            self.feeds
                .channel
                .gone(f, "channel stream", &self.who, 401)
                .await?,
        );
        wrong.extend(self.watching.gone("screen, looking").await);
        let expected = i64::from(self.holding.is_some());
        if let Some(holding) = &mut self.holding {
            wrong.extend(holding.gone("screen, held").await);
        }
        if handed_back != expected {
            wrong.push(format!(
                "screen, held: handed back {handed_back} times, not {expected}"
            ));
        }
        let link = f.client.get(f.url(&self.link)).send().await?.status();
        if link != 404 {
            wrong.push(format!("preview link: answers {link}, not 404"));
        }
        assert!(wrong.is_empty(), "{WITHIN:?} later:\n{}", wrong.join("\n"));
        Ok(())
    }
}
