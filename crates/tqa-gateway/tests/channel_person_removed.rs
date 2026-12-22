//! GW-I-463: a person removed from a channel, or who leaves it, takes their agents along. Nothing posted afterwards
//! reaches them, through no list, page, read or open stream; their agents aren't members, can do nothing there and
//! aren't woken; and a wake already queued for an agent that was removed, or from a channel that ended or was deleted,
//! never becomes a turn. The owner, the other
//! people and their agents, the agent's own work and its other channels stay, and so does a person who was only ever
//! there through an agent (ADR-0014 point 5). A to-do that someone who goes had taken and not reported on is free again.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::{Agent, WAKE, channel, post, runtime_call, text};
use futures::StreamExt as _;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{Fixture, TestResult, call, liveness};
use tqa_types::{ClientFrame, ConversationId};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for an open stream to have given a post it was going to give.
const SETTLE: Duration = Duration::from_secs(1);
const LATER: &str = "Posted later: the new salaries";

struct Person {
    id: Uuid,
    cookie: String,
}

async fn person(f: &Fixture, name: &str) -> Result<Person> {
    let (user, cookie) = f.member(&format!("{name}@example.invalid")).await?;
    Ok(Person {
        id: user.id,
        cookie,
    })
}

/// Kim's channel, with Lee in it and Lee's agent.
struct World {
    kim: Person,
    lee: Person,
    analyst: Agent,
    channel: String,
}

async fn world(f: &Fixture) -> Result<World> {
    f.admin().await?;
    let kim = person(f, "kim").await?;
    let lee = person(f, "lee").await?;
    let analyst = Agent::new(f, lee.id, "Analyst").await?;
    let channel = channel(f, &kim.cookie, "Salaries 2027", &[(&analyst, "member")]).await?;
    join(f, &kim, &channel, &lee).await?;
    Ok(World {
        kim,
        lee,
        analyst,
        channel,
    })
}

async fn join(f: &Fixture, owner: &Person, channel: &str, person: &Person) -> TestResult {
    let path = format!("/api/v1/channels/{channel}/members/user/{}", person.id);
    let body = Some(json!({"role": "member"}));
    let (status, answer) = call(f, Method::PUT, &path, &owner.cookie, (body, None)).await?;
    assert_eq!(status, 200, "{answer}");
    Ok(())
}

#[derive(Clone, Copy)]
enum Way {
    Removed,
    Left,
}

impl World {
    /// Kim removes Lee, or Lee leaves.
    async fn lee_goes(&self, f: &Fixture, way: Way) -> TestResult {
        let who = match way {
            Way::Removed => &self.kim,
            Way::Left => &self.lee,
        };
        let member = format!("user/{}", self.lee.id);
        take_out(f, &who.cookie, &self.channel, &member).await
    }
}

async fn take_out(f: &Fixture, cookie: &str, channel: &str, member: &str) -> TestResult {
    let path = format!("/api/v1/channels/{channel}/members/{member}");
    let (status, answer) = call(f, Method::DELETE, &path, cookie, (None, None)).await?;
    assert_eq!(status, 204, "{answer}");
    Ok(())
}

async fn get(f: &Fixture, cookie: &str, path: &str) -> Result<(u16, Value)> {
    call(f, Method::GET, path, cookie, (None, None)).await
}

/// The ids of the channel's members, people and agents, as `cookie`'s person is shown them.
async fn members(f: &Fixture, cookie: &str, channel: &str) -> Result<Vec<String>> {
    let path = format!("/api/v1/channels/{channel}/members");
    let (status, list) = get(f, cookie, &path).await?;
    assert_eq!(status, 200, "{list}");
    let items = list["items"].as_array().ok_or("items")?;
    Ok(items
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect())
}

/// An open channel stream, read as it comes.
struct Feed {
    seen: Arc<Mutex<String>>,
    reader: tokio::task::JoinHandle<()>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// Reads `response` into `seen` until it ends.
async fn read(response: reqwest::Response, seen: Arc<Mutex<String>>) {
    let mut body = response.bytes_stream();
    while let Some(Ok(chunk)) = body.next().await {
        let Ok(mut seen) = seen.lock() else { return };
        seen.push_str(&String::from_utf8_lossy(&chunk));
    }
}

impl Feed {
    async fn open(f: &Fixture, cookie: &str, channel: &str) -> Result<Self> {
        let response = support::stream_client()?
            .get(f.url(&format!("/api/v1/channels/{channel}/events?stream=1")))
            .header("origin", f.origin())
            .header("cookie", cookie)
            .send()
            .await?;
        assert_eq!(response.status(), 200);
        let seen = Arc::new(Mutex::new(String::new()));
        let kept = seen.clone();
        let reader = tokio::spawn(read(response, kept));
        Ok(Self { seen, reader })
    }
    fn saw(&self, words: &str) -> bool {
        self.seen.lock().is_ok_and(|seen| seen.contains(words))
    }
    async fn until(&self, words: &str) -> TestResult {
        tokio::time::timeout(liveness(), async {
            while !self.saw(words) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| format!("{words:?} never came on the stream").into())
    }
}

fn nothing_wrong(wrong: &[String]) {
    assert!(wrong.is_empty(), "after Lee was out: {wrong:#?}");
}

async fn sees_nothing_afterwards(pool: PgPool, way: Way) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let feed = Feed::open(f, &w.lee.cookie, &w.channel).await?;
        // Kim's own stream shows that the later post went out.
        let kims = Feed::open(f, &w.kim.cookie, &w.channel).await?;
        post(f, &w.kim.cookie, &w.channel, text("before"), None).await?;
        feed.until("before").await?;

        w.lee_goes(f, way).await?;
        post(f, &w.kim.cookie, &w.channel, text(LATER), None).await?;
        kims.until(LATER).await?;
        tokio::time::sleep(SETTLE).await;
        let mut wrong = Vec::new();
        if feed.saw(LATER) {
            wrong.push("the open stream gave the later post".to_owned());
        }
        let (status, list) = get(f, &w.lee.cookie, "/api/v1/channels").await?;
        assert_eq!(status, 200, "{list}");
        if list.to_string().contains(&w.channel) {
            wrong.push("the list of channels still has it".to_owned());
        }
        // A stream never ends by itself: only each answer's status is read.
        let client = support::stream_client()?;
        for part in ["", "/messages", "/members", "/tasks", "/events?stream=1"] {
            let path = format!("/api/v1/channels/{}{part}", w.channel);
            let request = client.get(f.url(&path));
            let status = request
                .header("origin", f.origin())
                .header("cookie", &w.lee.cookie)
                .send()
                .await?
                .status();
            if status != 404 {
                wrong.push(format!("GET …{part} answered {status}"));
            }
        }
        nothing_wrong(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_removed_they_see_nothing_posted_afterwards(pool: PgPool) -> TestResult {
    sees_nothing_afterwards(pool, Way::Removed).await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_leaving_they_see_nothing_posted_afterwards(pool: PgPool) -> TestResult {
    sees_nothing_afterwards(pool, Way::Left).await
}

/// `person`'s own message to their task, accepted.
async fn message(f: &Fixture, person: &Person, id: &ConversationId, words: &str) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    let key = Uuid::now_v7().to_string();
    let body = Some(json!({"text": words}));
    let (status, answer) = call(f, Method::POST, &path, &person.cookie, (body, Some(&key))).await?;
    assert_eq!(status, 202, "{answer}");
    Ok(())
}

/// The person's own words in the agent's next turn; a channel's wake is an error.
async fn own_turn(f: &Fixture, agent: &mut Agent) -> Result<String> {
    match agent.next(f, WAKE).await? {
        Some(ClientFrame::UserMessage {
            text,
            channel_wake: None,
            ..
        }) => Ok(text),
        other => Err(format!("not the person's own message: {other:?}").into()),
    }
}

async fn agent_can_do_nothing(pool: PgPool, way: Way) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        // Lee's own message runs the agent: a run a wake started never waits in the channel.
        message(f, &w.lee, &w.analyst.id, "Work on the salaries.").await?;
        own_turn(f, &mut w.analyst).await?;
        w.analyst.start(f).await?;
        let body = json!({"type": "proposal", "title": "3 % more", "text": "For everyone."});
        let proposal = post(f, &w.kim.cookie, &w.channel, body, None).await?;
        let body = json!({"type": "task", "title": "Check", "spec": "the sums"});
        let todo = post(f, &w.kim.cookie, &w.channel, body, None).await?;
        let token = w.analyst.token(f)?;
        let base = format!("/runtime/channels/{}", w.channel);
        let url = f.url(&format!("{base}/messages?since={todo}&wait=30"));
        let waiting = tokio::spawn(
            support::stream_client()?
                .get(url)
                .bearer_auth(&token)
                .send(),
        );
        tokio::time::sleep(SETTLE).await;
        assert!(!waiting.is_finished(), "the agent waits in the channel");

        w.lee_goes(f, way).await?;
        post(f, &w.kim.cookie, &w.channel, text(LATER), None).await?;
        let mut wrong = Vec::new();
        let agent = w.analyst.id.to_string();
        if members(f, &w.kim.cookie, &w.channel)
            .await?
            .contains(&agent)
        {
            wrong.push("the agent is still a member".to_owned());
        }
        let waited = tokio::time::timeout(liveness(), waiting).await???;
        let status = waited.status().as_u16();
        let told = waited.text().await?;
        if status != 403 || told.contains(LATER) {
            wrong.push(format!("the open wait answered {status}: {told}"));
        }
        // Its own run goes on, so each is refused as someone who isn't a member, never as a token that ended.
        let vote = json!({"type": "vote", "proposal_seq": proposal, "choice": "accept"});
        for (what, method, path, body) in [
            (
                "a post",
                Method::POST,
                "/messages".to_owned(),
                Some(json!({"body": text("hello")})),
            ),
            (
                "a vote",
                Method::POST,
                "/messages".to_owned(),
                Some(json!({"body": vote})),
            ),
            (
                "a claim",
                Method::POST,
                format!("/tasks/{todo}/claim"),
                None,
            ),
            ("a read", Method::GET, "/messages?since=0".to_owned(), None),
        ] {
            let (status, answer) =
                runtime_call(f, method, &format!("{base}{path}"), &token, body).await?;
            if (status, &answer["error"]["code"]) != (403, &json!("not_member")) {
                wrong.push(format!("{what} answered {status}"));
            }
        }
        nothing_wrong(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_removed_their_agent_can_do_nothing_there(pool: PgPool) -> TestResult {
    agent_can_do_nothing(pool, Way::Removed).await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_leaving_their_agent_can_do_nothing_there(pool: PgPool) -> TestResult {
    agent_can_do_nothing(pool, Way::Left).await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_removed_their_agent_isn_t_woken(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        // Before: Kim's post wakes it, and it reads.
        post(f, &w.kim.cookie, &w.channel, text("before"), None).await?;
        w.analyst.woken(f, &w.channel, 0).await?;
        w.analyst.start(f).await?;
        w.analyst.read(f, &w.channel, 0).await?;
        w.analyst.end(f).await?;

        w.lee_goes(f, Way::Removed).await?;
        post(f, &w.kim.cookie, &w.channel, text(LATER), None).await?;
        w.analyst.quiet(f).await
    }))
    .await
}

/// The wakes queued for the agent and not yet handed over.
async fn queued_wakes(f: &Fixture, agent: &Agent) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND starts_with(key, 'channel-wake:') \
         AND execution_status = 'queued'",
    )
    .bind(agent.uuid)
    .fetch_one(&f.pool)
    .await?)
}

/// Passes of the admission queue, so a turn that may start does.
async fn passes(f: &Fixture) -> TestResult {
    for _ in 0..10 {
        f.gateway.sandboxes().admission_pass_now().await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// Another task of Kim's has the installation's only slot.
async fn busy(f: &Fixture, kim: &Person) -> Result<Agent> {
    let mut busy = Agent::new(f, kim.id, "Kim's own work").await?;
    message(f, kim, &busy.id, "work").await?;
    own_turn(f, &mut busy).await?;
    busy.start(f).await?;
    Ok(busy)
}

/// Waits until the channel's wake for the agent is queued behind the slot.
async fn wake_queued(f: &Fixture, agent: &Agent) -> TestResult {
    let started = std::time::Instant::now();
    while queued_wakes(f, agent).await? == 0 {
        assert!(started.elapsed() < WAKE, "no wake was queued");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    passes(f).await?;
    assert!(
        f.backend.created(&agent.id).is_none(),
        "it waits for a slot"
    );
    Ok(())
}

const ONE_SLOT: &str = "[admission]\nslots=1";

/// What takes the reason for a queued wake away.
#[derive(Clone, Copy)]
enum Over {
    LeeRemoved,
    Ended,
    Deleted,
}

impl Over {
    async fn happens(self, f: &Fixture, w: &World) -> TestResult {
        let (method, path, done) = match self {
            Self::LeeRemoved => return w.lee_goes(f, Way::Removed).await,
            Self::Ended => (Method::POST, "/end", 200),
            Self::Deleted => (Method::DELETE, "", 204),
        };
        let path = format!("/api/v1/channels/{}{path}", w.channel);
        let (status, answer) = call(f, method, &path, &w.kim.cookie, (None, None)).await?;
        assert_eq!(status, done, "{answer}");
        Ok(())
    }
}

async fn a_queued_wake_goes(pool: PgPool, over: Over) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let w = world(f).await?;
        let mut busy = busy(f, &w.kim).await?;
        post(f, &w.kim.cookie, &w.channel, text("before"), None).await?;
        wake_queued(f, &w.analyst).await?;

        over.happens(f, &w).await?;
        // Kim's next task asks after the wake did. Whoever gets the free slot shows that the queue moved.
        let next = Agent::new(f, w.kim.id, "Kim's next work").await?;
        message(f, &w.kim, &next.id, "next").await?;
        busy.end(f).await?;
        let started = std::time::Instant::now();
        while f.backend.created(&w.analyst.id).is_none() && f.backend.created(&next.id).is_none() {
            assert!(started.elapsed() < liveness(), "nobody got the free slot");
            passes(f).await?;
        }
        let mut wrong = Vec::new();
        if f.backend.created(&w.analyst.id).is_some() {
            wrong.push("the queued wake got the slot and a sandbox".to_owned());
        }
        let left = queued_wakes(f, &w.analyst).await?;
        if left > 0 {
            wrong.push(format!("{left} wakes still queued"));
        }
        nothing_wrong(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_queued_wake_goes_with_their_person(pool: PgPool) -> TestResult {
    a_queued_wake_goes(pool, Over::LeeRemoved).await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_queued_wake_goes_with_an_ended_channel(pool: PgPool) -> TestResult {
    a_queued_wake_goes(pool, Over::Ended).await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_queued_wake_goes_with_a_deleted_channel(pool: PgPool) -> TestResult {
    a_queued_wake_goes(pool, Over::Deleted).await
}

// TEST: GW-I-463
/// The agent leaves Salaries while its wake from Tenders waits for the slot: that wake isn't Salaries' to withdraw.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_another_channel_s_queued_wake_stays(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let mut w = world(f).await?;
        let tenders = channel(f, &w.kim.cookie, "Tenders", &[(&w.analyst, "member")]).await?;
        let mut busy = busy(f, &w.kim).await?;
        post(f, &w.kim.cookie, &tenders, text("a new tender"), None).await?;
        wake_queued(f, &w.analyst).await?;

        let member = format!("conversation/{}", w.analyst.id);
        take_out(f, &w.kim.cookie, &w.channel, &member).await?;
        assert_eq!(queued_wakes(f, &w.analyst).await?, 1, "Tenders' wake stays");
        busy.end(f).await?;
        passes(f).await?;
        w.analyst.woken(f, &tenders, 0).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
/// An agent has one wake queued at a time, so Tenders' is held back while Salaries' waits. Salaries' withdrawn, it comes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_another_channel_s_wake_comes_after_the_withdrawn_one(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let mut w = world(f).await?;
        let tenders = channel(f, &w.kim.cookie, "Tenders", &[(&w.analyst, "member")]).await?;
        let mut busy = busy(f, &w.kim).await?;
        post(f, &w.kim.cookie, &w.channel, text("before"), None).await?;
        wake_queued(f, &w.analyst).await?;
        post(f, &w.kim.cookie, &tenders, text("a new tender"), None).await?;
        f.gateway.channel_wakes_now().await?;
        assert_eq!(queued_wakes(f, &w.analyst).await?, 1, "one at a time");

        let member = format!("conversation/{}", w.analyst.id);
        take_out(f, &w.kim.cookie, &w.channel, &member).await?;
        // As the sweep does.
        f.gateway.channel_wakes_now().await?;
        busy.end(f).await?;
        passes(f).await?;
        w.analyst.woken(f, &tenders, 0).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
/// Kim removes only the agent. Its wake from this channel goes; Lee's own message, queued behind it, doesn't.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_an_agent_s_own_queued_wake_goes_with_it(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let mut w = world(f).await?;
        let mut busy = busy(f, &w.kim).await?;
        post(f, &w.kim.cookie, &w.channel, text("before"), None).await?;
        wake_queued(f, &w.analyst).await?;
        message(f, &w.lee, &w.analyst.id, "my own question").await?;

        let member = format!("conversation/{}", w.analyst.id);
        take_out(f, &w.kim.cookie, &w.channel, &member).await?;
        busy.end(f).await?;
        passes(f).await?;
        let first = own_turn(f, &mut w.analyst).await?;
        assert!(first.contains("my own question"), "{first}");
        // Lee, a member still, sees the channel as before.
        let path = format!("/api/v1/channels/{}", w.channel);
        assert_eq!(get(f, &w.lee.cookie, &path).await?.0, 200);
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_everyone_else_stays(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        let sam = person(f, "sam").await?;
        // Noor is there only through an agent.
        let noor = person(f, "noor").await?;
        let kims = Agent::new(f, w.kim.id, "Kim's agent").await?;
        let mut sams = Agent::new(f, sam.id, "Sam's agent").await?;
        let noors = Agent::new(f, noor.id, "Noor's agent").await?;
        join(f, &w.kim, &w.channel, &sam).await?;
        for agent in [&kims, &sams, &noors] {
            let path = format!(
                "/api/v1/channels/{}/members/conversation/{}",
                w.channel, agent.id
            );
            let body = Some(json!({"role": "member"}));
            let (status, answer) = call(f, Method::PUT, &path, &w.kim.cookie, (body, None)).await?;
            assert_eq!(status, 200, "{answer}");
        }
        let tenders = channel(f, &w.kim.cookie, "Tenders", &[(&w.analyst, "member")]).await?;
        join(f, &w.kim, &tenders, &w.lee).await?;

        w.lee_goes(f, Way::Removed).await?;
        let there = members(f, &w.kim.cookie, &w.channel).await?;
        for id in [w.kim.id, sam.id, kims.uuid, sams.uuid, noors.uuid] {
            assert!(there.contains(&id.to_string()), "{id} is a member still");
        }
        assert!(!there.contains(&w.lee.id.to_string()), "Lee isn't");
        let path = format!("/api/v1/channels/{}", w.channel);
        for person in [&w.kim, &sam, &noor] {
            assert_eq!(get(f, &person.cookie, &path).await?.0, 200);
        }
        // Lee's other channel is as it was: Lee and the agent are in it, and it wakes the agent.
        let there = members(f, &w.lee.cookie, &tenders).await?;
        for id in [w.lee.id, w.analyst.uuid] {
            assert!(there.contains(&id.to_string()), "{id} is in Tenders still");
        }
        post(f, &w.kim.cookie, &tenders, text("a new tender"), None).await?;
        w.analyst.woken(f, &tenders, 0).await?;
        post(
            f,
            &w.kim.cookie,
            &w.channel,
            text("for those who are here"),
            None,
        )
        .await?;
        sams.woken(f, &w.channel, 0).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
/// The channel's owner can stop being a member. It is their channel still, so their agents stay and are woken.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_the_owner_s_agents_stay(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut kims = Agent::new(f, w.kim.id, "Kim's agent").await?;
        let path = format!(
            "/api/v1/channels/{}/members/conversation/{}",
            w.channel, kims.id
        );
        let body = Some(json!({"role": "member"}));
        let (status, answer) = call(f, Method::PUT, &path, &w.kim.cookie, (body, None)).await?;
        assert_eq!(status, 200, "{answer}");

        take_out(f, &w.kim.cookie, &w.channel, &format!("user/{}", w.kim.id)).await?;
        let there = members(f, &w.kim.cookie, &w.channel).await?;
        assert!(!there.contains(&w.kim.id.to_string()), "Kim isn't a member");
        for id in [kims.uuid, w.lee.id, w.analyst.uuid] {
            assert!(there.contains(&id.to_string()), "{id} is a member still");
        }
        post(f, &w.lee.cookie, &w.channel, text("for everyone"), None).await?;
        kims.woken(f, &w.channel, 0).await?;
        Ok(())
    }))
    .await
}

/// Who goes from the channel, and how.
#[derive(Clone, Copy, Debug)]
enum Going {
    /// Kim removes Lee.
    Lee,
    /// Lee leaves.
    LeeLeaving,
    /// Kim removes Lee's agent alone; Lee stays.
    AgentAlone,
}

impl Going {
    async fn goes(self, f: &Fixture, w: &World) -> TestResult {
        match self {
            Self::Lee => w.lee_goes(f, Way::Removed).await,
            Self::LeeLeaving => w.lee_goes(f, Way::Left).await,
            Self::AgentAlone => {
                let member = format!("conversation/{}", w.analyst.id);
                take_out(f, &w.kim.cookie, &w.channel, &member).await
            }
        }
    }
}

/// Kim's to-do for one; its seq.
async fn todo(f: &Fixture, w: &World, title: &str) -> Result<u64> {
    let body = json!({"type": "task", "title": title, "spec": "the sums", "claims": 1});
    post(f, &w.kim.cookie, &w.channel, body, None).await
}

/// `agent`'s run takes the to-do: the status and the answer.
async fn takes(f: &Fixture, w: &World, agent: &Agent, seq: u64) -> Result<(u16, Value)> {
    let path = format!("/runtime/channels/{}/tasks/{seq}/claim", w.channel);
    runtime_call(f, Method::POST, &path, &agent.token(f)?, None).await
}

/// How many have taken the to-do, as the board shows it.
async fn taken(f: &Fixture, w: &World, seq: u64) -> Result<usize> {
    let path = format!("/api/v1/channels/{}/tasks", w.channel);
    let (status, board) = get(f, &w.kim.cookie, &path).await?;
    assert_eq!(status, 200, "{board}");
    let items = board["items"].as_array().ok_or("items")?;
    let row = items
        .iter()
        .find(|item| item["task_seq"] == json!(seq))
        .ok_or("the to-do isn't on the board")?;
    Ok(row["claims"].as_array().ok_or("claims")?.len())
}

/// The channel's notices that this member's place on this to-do is free again.
async fn freed(f: &Fixture, w: &World, seq: u64, member: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM channel_messages WHERE channel_id = $1::uuid AND type = 'notice' \
         AND body->>'kind' = 'place_given_back' AND (body->>'task_seq')::bigint = $2 AND body->>'member_id' = $3",
    )
    .bind(&w.channel)
    .bind(i64::try_from(seq)?)
    .bind(member)
    .fetch_one(&f.pool)
    .await?)
}

/// The analyst, in a run of Lee's own, has reported on one to-do and taken another; Lee has taken a third.
async fn with_places(f: &Fixture, w: &mut World) -> Result<(u64, u64, u64)> {
    message(f, &w.lee, &w.analyst.id, "Work on the salaries.").await?;
    own_turn(f, &mut w.analyst).await?;
    w.analyst.start(f).await?;
    let reported = todo(f, w, "Check last year").await?;
    let open = todo(f, w, "Check this year").await?;
    let lees = todo(f, w, "Ask the bank").await?;
    let (status, answer) = takes(f, w, &w.analyst, reported).await?;
    assert_eq!(status, 201, "{answer}");
    let report = json!({"type": "report", "task_seq": reported, "status": "completed", "summary": "Checked."});
    w.analyst.post(f, &w.channel, report).await?;
    let (status, answer) = takes(f, w, &w.analyst, open).await?;
    assert_eq!(status, 201, "{answer}");
    let path = format!("/api/v1/channels/{}/tasks/{lees}/claim", w.channel);
    let key = Uuid::now_v7().to_string();
    let (status, answer) = call(f, Method::POST, &path, &w.lee.cookie, (None, Some(&key))).await?;
    assert_eq!(status, 201, "{answer}");
    Ok((reported, open, lees))
}

async fn their_places_are_free(pool: PgPool, going: Going) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        let mut kims = Agent::new(f, w.kim.id, "Kim's agent").await?;
        let path = format!(
            "/api/v1/channels/{}/members/conversation/{}",
            w.channel, kims.id
        );
        let body = Some(json!({"role": "member"}));
        let (status, answer) = call(f, Method::PUT, &path, &w.kim.cookie, (body, None)).await?;
        assert_eq!(status, 200, "{answer}");
        message(f, &w.kim, &kims.id, "Help with the salaries.").await?;
        own_turn(f, &mut kims).await?;
        kims.start(f).await?;
        let (reported, open, lees) = with_places(f, &mut w).await?;

        going.goes(f, &w).await?;
        let mut wrong = Vec::new();
        if taken(f, &w, reported).await? != 1 {
            wrong.push("the to-do it had reported on lost its report's author".to_owned());
        }
        let lees_stays = usize::from(matches!(going, Going::AgentAlone));
        let (analyst, lee) = (w.analyst.id.to_string(), w.lee.id.to_string());
        for (what, seq, member, stays) in [
            ("the agent's", open, &analyst, 0),
            ("Lee's", lees, &lee, lees_stays),
        ] {
            let now = taken(f, &w, seq).await?;
            if now != stays {
                wrong.push(format!("{what} to-do is taken by {now}, not {stays}"));
            }
            let notices = freed(f, &w, seq, member).await?;
            if usize::try_from(notices)? != 1 - stays {
                wrong.push(format!("{notices} notices about {what} place"));
            }
        }
        if freed(f, &w, reported, &analyst).await? != 0 {
            wrong.push("a notice about the to-do it had reported on".to_owned());
        }
        let (status, answer) = takes(f, &w, &kims, open).await?;
        if status != 201 {
            wrong.push(format!(
                "Kim's agent can't take the agent's to-do: {status} {}",
                answer["error"]["code"]
            ));
        }
        nothing_wrong(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_removed_their_to_dos_are_free(pool: PgPool) -> TestResult {
    their_places_are_free(pool, Going::Lee).await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_leaving_their_to_dos_are_free(pool: PgPool) -> TestResult {
    their_places_are_free(pool, Going::LeeLeaving).await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_an_agent_removed_alone_frees_its_to_do(pool: PgPool) -> TestResult {
    their_places_are_free(pool, Going::AgentAlone).await
}

// TEST: GW-I-463
/// The agent has voted on two proposals when Kim removes Lee. The decided one stays decided. On the open one its vote
/// counts no more, nor does Lee or the agent among those who vote: Kim's alone decides. The log keeps the votes.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_their_agent_s_vote_counts_no_more(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        message(f, &w.lee, &w.analyst.id, "Vote for me.").await?;
        own_turn(f, &mut w.analyst).await?;
        w.analyst.start(f).await?;
        let vote =
            |seq: u64, choice: &str| json!({"type": "vote", "proposal_seq": seq, "choice": choice});
        let proposal = json!({"type": "proposal", "title": "Raise them", "text": "by 2 %"});
        let decided = post(f, &w.kim.cookie, &w.channel, proposal.clone(), None).await?;
        w.analyst.post(f, &w.channel, vote(decided, "accept")).await?;
        post(f, &w.lee.cookie, &w.channel, vote(decided, "accept"), None).await?;
        let open = post(f, &w.kim.cookie, &w.channel, proposal, None).await?;
        w.analyst.post(f, &w.channel, vote(open, "accept")).await?;
        let outcomes = async || -> Result<Vec<(i64, String)>> {
            Ok(sqlx::query_as(
                "SELECT proposal_seq, body->>'outcome' FROM channel_messages \
                 WHERE channel_id = $1::uuid AND type = 'decision' ORDER BY seq",
            )
            .bind(&w.channel)
            .fetch_all(&f.pool)
            .await?)
        };
        let before = vec![(i64::try_from(decided)?, "accepted".to_owned())];
        assert_eq!(outcomes().await?, before, "two of three accepted the first");

        w.lee_goes(f, Way::Removed).await?;
        assert_eq!(outcomes().await?, before, "leaving decides nothing by itself");
        post(f, &w.kim.cookie, &w.channel, vote(open, "reject"), None).await?;
        let mut after = before;
        after.push((i64::try_from(open)?, "rejected".to_owned()));
        assert_eq!(outcomes().await?, after);
        let votes: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM channel_messages WHERE channel_id = $1::uuid AND type = 'vote' AND author_id = $2",
        )
        .bind(&w.channel)
        .bind(w.analyst.id.to_string())
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(votes, 2, "the log keeps what was voted");
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
/// A channel takes only so many messages a day, and a notice is one. A full day never keeps someone in.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_full_day_never_keeps_them_in(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        let (_, open, _) = with_places(f, &mut w).await?;
        sqlx::query(
            "INSERT INTO channel_messages (channel_id, seq, author_kind, author_id, author_name, type, body) \
             SELECT c.id, c.last_seq + n, 'user', c.owner_id::text, 'Kim', 'text', \
             '{\"type\": \"text\", \"text\": \"one of many\"}'::jsonb \
             FROM channels c, generate_series(1, $2) n WHERE c.id = $1::uuid",
        )
        .bind(&w.channel)
        .bind(i64::from(tqa_types::MAX_CHANNEL_MESSAGES_PER_DAY))
        .execute(&f.pool)
        .await?;
        sqlx::query("UPDATE channels SET last_seq = last_seq + $2 WHERE id = $1::uuid")
            .bind(&w.channel)
            .bind(i64::from(tqa_types::MAX_CHANNEL_MESSAGES_PER_DAY))
            .execute(&f.pool)
            .await?;

        // It asserts that the removal is answered as ever.
        w.lee_goes(f, Way::Removed).await?;
        let mut wrong = Vec::new();
        let there = members(f, &w.kim.cookie, &w.channel).await?;
        if there.contains(&w.analyst.id.to_string()) {
            wrong.push("the agent is still a member".to_owned());
        }
        let held: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM channel_claims WHERE channel_id = $1::uuid AND task_seq = $2",
        )
        .bind(&w.channel)
        .bind(i64::try_from(open)?)
        .fetch_one(&f.pool)
        .await?;
        if held > 0 {
            wrong.push("the agent's to-do is still taken".to_owned());
        }
        nothing_wrong(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
/// A control: switched off, Lee may come back, so the places stay, Lee's own and the agent's.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_switched_off_they_keep_their_to_dos(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        let (_, open, lees) = with_places(f, &mut w).await?;
        let (_, admin) = f.login("admin@example.invalid").await?;
        let path = format!("/api/v1/users/{}", w.lee.id);
        let off = Some(json!({"disabled": true}));
        let (status, answer) = call(f, Method::PATCH, &path, &admin, (off, None)).await?;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(
            (taken(f, &w, open).await?, taken(f, &w, lees).await?),
            (1, 1)
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
/// The agent is taken out with its wake still queued, and added again: the next post wakes it, once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_added_again_the_next_post_wakes_it(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let mut w = world(f).await?;
        let mut busy = busy(f, &w.kim).await?;
        post(f, &w.kim.cookie, &w.channel, text("before"), None).await?;
        wake_queued(f, &w.analyst).await?;
        Going::AgentAlone.goes(f, &w).await?;

        let path = format!(
            "/api/v1/channels/{}/members/conversation/{}",
            w.channel, w.analyst.id
        );
        let body = Some(json!({"role": "member"}));
        let (status, answer) = call(f, Method::PUT, &path, &w.kim.cookie, (body, None)).await?;
        assert_eq!(status, 200, "{answer}");
        let next = post(f, &w.kim.cookie, &w.channel, text("you again"), None).await?;
        f.gateway.channel_wakes_now().await?;
        assert_eq!(queued_wakes(f, &w.analyst).await?, 1, "one wake waits");
        busy.end(f).await?;
        passes(f).await?;
        let woken = w.analyst.wake(f, WAKE).await?;
        let (words, wake) = woken.ok_or("the next post didn't wake it")?;
        assert_eq!(wake.channel.as_str(), w.channel, "{words}");
        w.analyst.start(f).await?;
        let seen = w.analyst.read(f, &w.channel, wake.after).await?;
        assert!(seen.contains(&next), "{seen:?} has {next}");
        w.analyst.end(f).await?;
        w.analyst.quiet(f).await
    }))
    .await
}
