//! GW-I-475: in a channel an agent never may more than its person there (ADR-0014 point 5). Someone who reads only adds
//! their agents as readers too and can't raise one; made a reader, their agents become readers with them: a wake still
//! queued is withdrawn, a place they haven't reported on is free, and their votes on an open proposal count no more.
//! Made a member again, they raise their agents themselves. The channel's owner isn't held by it, and nobody else's
//! agents, nor the same person's in another channel, change.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/log_capture.rs"]
mod log_capture;
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::{Agent, WAKE, channel, post, runtime_call, text};
use reqwest::Method;
use same_instant::until_waiting;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use support::{Fixture, TestResult, call, liveness};
use tqa_types::{ClientFrame, SandboxState, ServerFrame};
use tracing::instrument::WithSubscriber;
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const ONE_SLOT: &str = "[admission]\nslots=1";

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

/// Kim's channel, with Lee in it.
struct World {
    kim: Person,
    lee: Person,
    channel: String,
}

async fn world(f: &Fixture, lees_role: &str) -> Result<World> {
    f.admin().await?;
    let kim = person(f, "kim").await?;
    let lee = person(f, "lee").await?;
    let channel = channel(f, &kim.cookie, "Salaries 2027", &[]).await?;
    let w = World { kim, lee, channel };
    w.lees(f, lees_role).await?;
    Ok(w)
}

fn refused(answer: &(u16, Value)) -> bool {
    answer.0 == 403 && answer.1["error"]["code"] == "observer"
}

impl World {
    /// `who` adds the member (`user/…` or `conversation/…`), or changes its role.
    async fn put(
        &self,
        f: &Fixture,
        who: &Person,
        member: &str,
        role: &str,
    ) -> Result<(u16, Value)> {
        let path = format!("/api/v1/channels/{}/members/{member}", self.channel);
        let body = Some(json!({"role": role}));
        call(f, Method::PUT, &path, &who.cookie, (body, None)).await
    }

    async fn set(&self, f: &Fixture, who: &Person, member: &str, role: &str) -> TestResult {
        let (status, answer) = self.put(f, who, member, role).await?;
        assert_eq!(status, 200, "{member} as {role}: {answer}");
        Ok(())
    }

    /// Kim gives Lee this role.
    async fn lees(&self, f: &Fixture, role: &str) -> TestResult {
        self.set(f, &self.kim, &format!("user/{}", self.lee.id), role)
            .await
    }

    /// The member's role as Kim is shown it; none when it isn't there.
    async fn role(&self, f: &Fixture, member: &str) -> Result<Option<String>> {
        role_in(f, &self.kim, &self.channel, member).await
    }

    /// Kim's to-do for one; its seq.
    async fn todo(&self, f: &Fixture) -> Result<u64> {
        let body = json!({"type": "task", "title": "Check", "spec": "the sums", "claims": 1});
        post(f, &self.kim.cookie, &self.channel, body, None).await
    }

    async fn proposal(&self, f: &Fixture) -> Result<u64> {
        let body = json!({"type": "proposal", "title": "Raise them", "text": "by 2 %"});
        post(f, &self.kim.cookie, &self.channel, body, None).await
    }

    /// What `agent`'s run posts: the status and the answer.
    async fn says(&self, f: &Fixture, agent: &Agent, body: Value) -> Result<(u16, Value)> {
        let path = format!("/runtime/channels/{}/messages", self.channel);
        let body = Some(json!({"body": body}));
        runtime_call(f, Method::POST, &path, &agent.token(f)?, body).await
    }

    async fn takes(&self, f: &Fixture, agent: &Agent, todo: u64) -> Result<(u16, Value)> {
        let path = format!("/runtime/channels/{}/tasks/{todo}/claim", self.channel);
        runtime_call(f, Method::POST, &path, &agent.token(f)?, None).await
    }
}

async fn role_in(f: &Fixture, who: &Person, channel: &str, member: &str) -> Result<Option<String>> {
    let path = format!("/api/v1/channels/{channel}/members");
    let (status, list) = call(f, Method::GET, &path, &who.cookie, (None, None)).await?;
    assert_eq!(status, 200, "{list}");
    let id = member.rsplit('/').next();
    let items = list["items"].as_array().ok_or("items")?;
    Ok(items
        .iter()
        .find(|item| item["id"].as_str() == id)
        .and_then(|item| item["role"].as_str().map(str::to_owned)))
}

fn as_member(agent: &Agent) -> String {
    format!("conversation/{}", agent.id)
}

fn vote(proposal: u64, choice: &str) -> Value {
    json!({"type": "vote", "proposal_seq": proposal, "choice": choice})
}

fn observer() -> String {
    "observer".to_owned()
}

fn member() -> String {
    "member".to_owned()
}

/// `agent` is in a run that its person's own message started.
async fn at_work(f: &Fixture, who: &Person, agent: &mut Agent) -> TestResult {
    let path = format!("/api/v1/conversations/{}/messages", agent.id);
    let key = Uuid::now_v7().to_string();
    let body = Some(json!({"text": "Work on the salaries."}));
    let (status, answer) = call(f, Method::POST, &path, &who.cookie, (body, Some(&key))).await?;
    assert_eq!(status, 202, "{answer}");
    match agent.next(f, WAKE).await? {
        Some(ClientFrame::UserMessage {
            channel_wake: None, ..
        }) => agent.start(f).await,
        other => Err(format!("not the person's own message: {other:?}").into()),
    }
}

fn nothing_wrong(wrong: &[String]) {
    assert!(wrong.is_empty(), "Lee reads only: {wrong:#?}");
}

// TEST: GW-I-475
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_who_reads_only_adds_no_agent_that_votes(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f, "observer").await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        let added = w.put(f, &w.lee, &as_member(&analyst), "member").await?;
        assert!(refused(&added), "{added:?}");
        assert_eq!(w.role(f, &as_member(&analyst)).await?, None);
        Ok(())
    })
    .await
}

// TEST: GW-I-475
/// A control, green before the rule too: the agent they may add reads, and does no more than they do.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_who_reads_only_adds_an_agent_that_reads_only(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f, "observer").await?;
        let mut analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        w.set(f, &w.lee, &as_member(&analyst), "observer").await?;
        assert_eq!(w.role(f, &as_member(&analyst)).await?, Some(observer()));
        at_work(f, &w.lee, &mut analyst).await?;
        let (todo, proposal) = (w.todo(f).await?, w.proposal(f).await?);
        assert_eq!(analyst.read(f, &w.channel, 0).await?, [todo, proposal]);
        let mut wrong = Vec::new();
        for (what, answer) in [
            ("its post", w.says(f, &analyst, text("Hello")).await?),
            (
                "its vote",
                w.says(f, &analyst, vote(proposal, "accept")).await?,
            ),
            ("its claim", w.takes(f, &analyst, todo).await?),
        ] {
            if !refused(&answer) {
                wrong.push(format!("{what}: {answer:?}"));
            }
        }
        nothing_wrong(&wrong);
        analyst.end(f).await?;
        post(f, &w.kim.cookie, &w.channel, text("Anyone there?"), None).await?;
        analyst.quiet(f).await
    }))
    .await
}

/// How many of the channel's wakes for the agent are queued and not yet handed over.
async fn queued_wakes(f: &Fixture, agent: &Agent) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND starts_with(key, 'channel-wake:') \
         AND execution_status = 'queued'",
    )
    .bind(agent.uuid)
    .fetch_one(&f.pool)
    .await?)
}

/// Waits until a wake of the agent's is queued and recorded as one. The record comes a step behind the turn, and what
/// takes a wake back looks for it: a change made in between is GW-I-649's.
async fn a_wake_waits(f: &Fixture, agent: &Agent) -> TestResult {
    let started = Instant::now();
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM idempotency i JOIN channel_wakes w ON w.conversation_id = i.conversation_id \
         AND w.key = i.key WHERE i.conversation_id = $1 AND i.execution_status = 'queued')",
    )
    .bind(agent.uuid)
    .fetch_one(&f.pool)
    .await?
    {
        assert!(started.elapsed() < WAKE, "no wake was queued");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// What is still wrong for an agent whose vote and whose place on a to-do Lee's new role should have ended.
async fn still_counts(f: &Fixture, w: &World, (todo, proposal): (u64, u64)) -> Result<Vec<String>> {
    let mut wrong = Vec::new();
    let places: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM channel_claims WHERE channel_id = $1::uuid AND task_seq = $2",
    )
    .bind(&w.channel)
    .bind(i64::try_from(todo)?)
    .fetch_one(&f.pool)
    .await?;
    let notices = channel_agent::notices(f, &w.channel, "place_given_back").await?;
    if (places, notices) != (0, 1) {
        wrong.push(format!(
            "the to-do: {places} places taken, {notices} notices that one is free"
        ));
    }
    let path = format!("/api/v1/channels/{}/proposals/{proposal}", w.channel);
    let (status, open) = call(f, Method::GET, &path, &w.kim.cookie, (None, None)).await?;
    assert_eq!(status, 200, "{open}");
    let counted = (
        &open["voting_members"],
        &open["tally"]["accept"],
        &open["state"],
    );
    if counted != (&json!(1), &json!(0), &json!("open")) {
        wrong.push(format!(
            "the proposal (who votes, for it, its state): {counted:?}"
        ));
    }
    Ok(wrong)
}

// TEST: GW-I-475
/// Lee has two agents there. The analyst, in a run of Lee's own that has the only slot, has voted and taken a to-do; the
/// other one's wake waits for the slot.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_made_a_reader_their_agents_read_only_too(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let w = world(f, "member").await?;
        let mut analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        let second = Agent::new(f, w.lee.id, "Second").await?;
        for agent in [&analyst, &second] {
            w.set(f, &w.lee, &as_member(agent), "member").await?;
        }
        at_work(f, &w.lee, &mut analyst).await?;
        let (todo, proposal) = (w.todo(f).await?, w.proposal(f).await?);
        for (status, answer) in [
            w.takes(f, &analyst, todo).await?,
            w.says(f, &analyst, vote(proposal, "accept")).await?,
        ] {
            assert_eq!(status, 201, "{answer}");
        }
        a_wake_waits(f, &second).await?;

        w.lees(f, "observer").await?;
        let mut wrong = still_counts(f, &w, (todo, proposal)).await?;
        for (name, agent) in [("the analyst", &analyst), ("the other one", &second)] {
            let role = w.role(f, &as_member(agent)).await?;
            if role != Some(observer()) {
                wrong.push(format!("{name} is {role:?}"));
            }
            let queued = queued_wakes(f, agent).await?;
            if queued > 0 {
                wrong.push(format!("{name} has {queued} wakes queued"));
            }
        }
        // Kim's own work asks after the wake did: whoever gets the free slot shows that the queue moved.
        let next = Agent::new(f, w.kim.id, "Kim's next work").await?;
        let path = format!("/api/v1/conversations/{}/messages", next.id);
        let body = Some(json!({"text": "next"}));
        let sent = call(f, Method::POST, &path, &w.kim.cookie, (body, Some("next"))).await?;
        assert_eq!(sent.0, 202, "{}", sent.1);
        analyst.end(f).await?;
        let started = Instant::now();
        while f.backend.created(&second.id).is_none() && f.backend.created(&next.id).is_none() {
            assert!(started.elapsed() < liveness(), "nobody got the free slot");
            f.gateway.sandboxes().admission_pass_now().await?;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if f.backend.created(&second.id).is_some() {
            wrong.push("the queued wake got the slot and a sandbox".to_owned());
        }
        nothing_wrong(&wrong);
        // Kim is the only one who votes now.
        post(f, &w.kim.cookie, &w.channel, vote(proposal, "reject"), None).await?;
        let outcome: Vec<String> = sqlx::query_scalar(
            "SELECT body->>'outcome' FROM channel_messages WHERE channel_id = $1::uuid AND type = 'decision'",
        )
        .bind(&w.channel)
        .fetch_all(&f.pool)
        .await?;
        assert_eq!(outcome, ["rejected"]);
        Ok(())
    }))
    .await
}

// TEST: GW-I-475
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_who_reads_only_raises_no_agent(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f, "observer").await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        w.set(f, &w.lee, &as_member(&analyst), "observer").await?;
        let raised = w.put(f, &w.lee, &as_member(&analyst), "member").await?;
        let role = w.role(f, &as_member(&analyst)).await?;
        assert!(
            refused(&raised) && role == Some(observer()),
            "{raised:?}, and it is {role:?}"
        );
        // What it has already, said again, is no raise.
        w.set(f, &w.lee, &as_member(&analyst), "observer").await
    })
    .await
}

// TEST: GW-I-475
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_a_member_again_they_raise_their_agents_themselves(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f, "member").await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        w.set(f, &w.lee, &as_member(&analyst), "member").await?;
        w.lees(f, "observer").await?;
        w.lees(f, "member").await?;
        assert_eq!(
            w.role(f, &as_member(&analyst)).await?,
            Some(observer()),
            "it was raised by itself"
        );
        w.set(f, &w.lee, &as_member(&analyst), "member").await?;
        assert_eq!(w.role(f, &as_member(&analyst)).await?, Some(member()));
        Ok(())
    })
    .await
}

/// Lee adds an agent in the same instant as Kim makes Lee a reader: both wait for the channel's row, `lee_first` or not.
/// What Lee was answered, and the agent's role afterwards.
async fn added_as_lee_is_lowered(f: &Fixture, lee_first: bool) -> Result<(u16, Option<String>)> {
    let w = world(f, "member").await?;
    let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
    let agent = as_member(&analyst);
    let lees = format!("user/{}", w.lee.id);
    let mut held = f.pool.begin().await?;
    sqlx::query("SELECT id FROM channels WHERE id = $1::uuid FOR UPDATE")
        .bind(&w.channel)
        .execute(&mut *held)
        .await?;
    let turn = |second: bool| i64::from(second);
    let add = async {
        until_waiting(&f.pool, turn(!lee_first)).await?;
        w.put(f, &w.lee, &agent, "member").await
    };
    let lower = async {
        until_waiting(&f.pool, turn(lee_first)).await?;
        w.put(f, &w.kim, &lees, "observer").await
    };
    let release = async {
        until_waiting(&f.pool, 2).await?;
        held.rollback().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let (added, lowered, released) = tokio::join!(add, lower, release);
    released?;
    let (status, answer) = lowered?;
    assert_eq!(status, 200, "{answer}");
    Ok((added?.0, w.role(f, &agent).await?))
}

// TEST: GW-I-475
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_an_agent_added_behind_the_change_is_refused(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        assert_eq!(added_as_lee_is_lowered(f, false).await?, (403, None));
        Ok(())
    })
    .await
}

// TEST: GW-I-475
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_an_agent_added_just_before_the_change_reads_only(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        assert_eq!(
            added_as_lee_is_lowered(f, true).await?,
            (200, Some(observer()))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-475
/// A control, green before the rule too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_the_owner_s_choice_and_everyone_else_s_agents_stay(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f, "member").await?;
        let sam = person(f, "sam").await?;
        let noor = person(f, "noor").await?;
        w.set(f, &w.kim, &format!("user/{}", sam.id), "member")
            .await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        let sams = Agent::new(f, sam.id, "Sam's agent").await?;
        // Noor isn't in the channel: their agent has what Kim gave it.
        let noors = Agent::new(f, noor.id, "Noor's agent").await?;
        let kims = Agent::new(f, w.kim.id, "Kim's agent").await?;
        for agent in [&analyst, &sams, &noors, &kims] {
            w.set(f, &w.kim, &as_member(agent), "member").await?;
        }
        let elsewhere = channel(f, &w.lee.cookie, "Tenders", &[(&analyst, "member")]).await?;

        w.lees(f, "observer").await?;
        let others = [("Sam's", &sams), ("Noor's", &noors), ("Kim's", &kims)];
        for (whose, agent) in others {
            assert_eq!(
                w.role(f, &as_member(agent)).await?,
                Some(member()),
                "{whose}"
            );
        }
        let there = role_in(f, &w.lee, &elsewhere, &as_member(&analyst)).await?;
        assert_eq!(there, Some(member()), "Lee's agent in another channel");
        // Kim decides who votes in this channel, Lee's agent too.
        w.set(f, &w.kim, &as_member(&analyst), "member").await?;
        assert_eq!(
            w.role(f, &as_member(&analyst)).await?,
            Some(member()),
            "Kim's choice"
        );
        // Kim's own role changes nothing about what Kim may decide.
        w.set(f, &w.kim, &format!("user/{}", w.kim.id), "observer")
            .await?;
        assert_eq!(
            w.role(f, &as_member(&kims)).await?,
            Some(member()),
            "Kim reads only"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-475
/// The owner lets Lee's agent speak though Lee reads only, on purpose (decided on 25 Dec 2026). That choice stands: when
/// Lee renames it, which says its role again, and when Lee is set to read only once more. It ends when Lee, a member in
/// between, is made a reader again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_the_owner_s_choice_for_a_reader_s_agent_stands(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f, "observer").await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        let agent = as_member(&analyst);
        w.set(f, &w.kim, &agent, "member").await?;
        let path = format!("/api/v1/channels/{}/members/{agent}", w.channel);
        let renamed = Some(json!({"role": "member", "name": "Auditor"}));
        let (status, answer) = call(f, Method::PUT, &path, &w.lee.cookie, (renamed, None)).await?;
        assert_eq!(
            (status, &answer["name"]),
            (200, &json!("Auditor")),
            "{answer}"
        );
        w.lees(f, "observer").await?;
        assert_eq!(
            w.role(f, &agent).await?,
            Some(member()),
            "nothing changed for Lee"
        );
        w.lees(f, "member").await?;
        w.lees(f, "observer").await?;
        assert_eq!(
            w.role(f, &agent).await?,
            Some(observer()),
            "Lee was made a reader"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-475
/// By their address, as the page does it, the same: and one agent made a reader alone loses its queued wake too.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_475_by_email_and_an_agent_alone(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let w = world(f, "member").await?;
        let mut busy = Agent::new(f, w.kim.id, "Kim's work").await?;
        at_work(f, &w.kim, &mut busy).await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        let second = Agent::new(f, w.lee.id, "Second").await?;
        for agent in [&analyst, &second] {
            w.set(f, &w.lee, &as_member(agent), "member").await?;
        }
        post(f, &w.kim.cookie, &w.channel, text("Anyone there?"), None).await?;
        for agent in [&analyst, &second] {
            a_wake_waits(f, agent).await?;
        }
        w.set(f, &w.kim, &as_member(&second), "observer").await?;
        assert_eq!(
            queued_wakes(f, &second).await?,
            0,
            "the one made a reader alone"
        );
        assert_eq!(queued_wakes(f, &analyst).await?, 1, "the other one");
        let path = format!("/api/v1/channels/{}/members", w.channel);
        let body = Some(json!({"email": "lee@example.invalid", "role": "observer"}));
        let (status, answer) = call(f, Method::PUT, &path, &w.kim.cookie, (body, None)).await?;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(w.role(f, &as_member(&analyst)).await?, Some(observer()));
        assert_eq!(queued_wakes(f, &analyst).await?, 0);
        Ok(())
    }))
    .await
}

/// Where the wake is held when the change comes: before it is queued, on its task's row, or queued and not yet committed.
#[derive(Clone, Copy, Debug)]
enum Held {
    Before,
    AtCommit,
}

/// What takes the wake's ground away: its agent's person is made a reader, it alone is, it leaves, or the channel ends.
#[derive(Clone, Copy, Debug)]
enum Change {
    Person,
    Agent,
    Removed,
    Ended,
}

impl Change {
    async fn made(self, f: &Fixture, w: &World, agent: &Agent) -> Result<(u16, Value)> {
        let channel = format!("/api/v1/channels/{}", w.channel);
        match self {
            Self::Person => {
                w.put(f, &w.kim, &format!("user/{}", w.lee.id), "observer")
                    .await
            }
            Self::Agent => w.put(f, &w.kim, &as_member(agent), "observer").await,
            Self::Removed => {
                let path = format!("{channel}/members/{}", as_member(agent));
                call(f, Method::DELETE, &path, &w.kim.cookie, (None, None)).await
            }
            Self::Ended => {
                let path = format!("{channel}/end");
                let key = Uuid::now_v7().to_string();
                call(f, Method::POST, &path, &w.kim.cookie, (None, Some(&key))).await
            }
        }
    }
}

/// A wake that was on its way when `change` was made goes nowhere: the next pass that gives out places takes it back, so
/// it gets no sandbox and no turn. Nothing here depends on how fast anything is. Only a wake that has to wait is meant: with a
/// slot free it is admitted as it is stored, and a change in that very moment still leaves a sandbox started for nothing;
/// the turn is dropped as it is claimed (GW-I-463).
async fn comes_to_nothing(pool: PgPool, held: Held, change: Change) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let w = world(f, "member").await?;
        // The only slot is taken, so a queued wake stays queued.
        let mut busy = Agent::new(f, w.kim.id, "Kim's work").await?;
        at_work(f, &w.kim, &mut busy).await?;
        let mut analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        w.set(f, &w.lee, &as_member(&analyst), "member").await?;
        let side = same_instant::side_pool(f).await?;
        let gate = match held {
            Held::Before => same_instant::hold_task(&side, &analyst.id).await?,
            Held::AtCommit => same_instant::hold_stored_turns(&side).await?,
        };
        post(f, &w.kim.cookie, &w.channel, text("Anyone there?"), None).await?;
        until_waiting(&side, 1).await?;
        assert_eq!(queued_wakes(f, &analyst).await?, 0, "control: on its way");

        // The change is through, or it waits for the wake that is on its way: either is right.
        let done = AtomicBool::new(false);
        let changing = async {
            let answer = change.made(f, &w, &analyst).await;
            done.store(true, Ordering::SeqCst);
            answer
        };
        let releasing = async {
            same_instant::until_done_or_waiting(&side, &done, 2).await?;
            gate.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (changed, released) = tokio::join!(changing, releasing);
        released?;
        let (status, answer) = changed?;
        assert!((200..300).contains(&status), "{status} {answer}");

        // The next pass begins only once the held one is over.
        f.gateway.channel_wakes_now().await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        let mut wrong = Vec::new();
        if queued_wakes(f, &analyst).await? > 0 {
            wrong.push("the wake still waits for a place");
        }
        // The slot is free now.
        busy.end(f).await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        let turn = analyst.next(f, channel_agent::QUIET).await?;
        if f.backend.created(&analyst.id).is_some() {
            wrong.push("it got a sandbox");
        }
        if turn.is_some() {
            wrong.push("it was handed over");
        }
        assert!(
            wrong.is_empty(),
            "held {held:?}, then {change:?}: {wrong:?}"
        );
        Ok(())
    }))
    .await
}

macro_rules! no_wake_behind {
    ($($name:ident: $held:ident, $change:ident;)*) => {$(
        // TEST: GW-I-649
        #[sqlx::test]
        #[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
        async fn $name(pool: PgPool) -> TestResult {
            comes_to_nothing(pool, Held::$held, Change::$change).await
        }
    )*};
}
no_wake_behind! {
    gw_i_649_no_wake_is_queued_behind_its_person_s_new_role: Before, Person;
    gw_i_649_no_wake_is_queued_behind_its_own_new_role: Before, Agent;
    gw_i_649_no_wake_is_queued_behind_its_removal: Before, Removed;
    gw_i_649_no_wake_is_queued_behind_the_channel_s_end: Before, Ended;
    gw_i_649_a_wake_at_its_commit_goes_with_its_person_s_role: AtCommit, Person;
    gw_i_649_a_wake_at_its_commit_goes_with_its_own_role: AtCommit, Agent;
    gw_i_649_a_wake_at_its_commit_goes_with_its_member: AtCommit, Removed;
    gw_i_649_a_wake_at_its_commit_goes_with_the_channel: AtCommit, Ended;
}

/// Reads the open page's stream until it is told so: the task waits for a place, or it no longer does.
async fn told(stream: &mut support::stream::Stream, waits: bool) -> TestResult {
    for _ in 0..16 {
        if let (None, ServerFrame::SessionReady { sandbox, queue, .. }) = stream.next().await?
            && (sandbox.state == SandboxState::Queued, queue.is_some()) == (waits, waits)
        {
            return Ok(());
        }
    }
    Err(format!("the page wasn't told: waits {waits}").into())
}

// TEST: GW-I-649
/// The wake is stored and its agent's open page says that it waits; the wake's own record is a step behind, so the change
/// doesn't find it. The pass takes it back, and the page is told.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_649_the_open_page_no_longer_says_that_it_waits(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let w = world(f, "member").await?;
        let mut busy = Agent::new(f, w.kim.id, "Kim's work").await?;
        at_work(f, &w.kim, &mut busy).await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        w.set(f, &w.lee, &as_member(&analyst), "member").await?;
        let mut page = f.stream(&analyst.id, &w.lee.cookie, 0).await?;
        post(f, &w.kim.cookie, &w.channel, text("Anyone there?"), None).await?;
        a_wake_waits(f, &analyst).await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        told(&mut page, true).await?;
        sqlx::query("DELETE FROM channel_wakes WHERE conversation_id = $1")
            .bind(analyst.uuid)
            .execute(&f.pool)
            .await?;
        w.set(f, &w.kim, &as_member(&analyst), "observer").await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        assert_eq!(queued_wakes(f, &analyst).await?, 0);
        told(&mut page, false).await
    }))
    .await
}

/// The statements that one pass of the admission sends.
async fn one_pass(f: &Fixture) -> Result<Vec<String>> {
    let capture = log_capture::Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(capture.clone())
        .finish();
    f.gateway
        .sandboxes()
        .admission_pass_now()
        .with_subscriber(subscriber)
        .await?;
    Ok(capture
        .text()?
        .lines()
        .filter(|line| line.contains("sqlx::query"))
        .map(str::to_owned)
        .collect())
}

// TEST: GW-I-649
/// The pass runs every second: it asks once who may still be woken, however many wait.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_649_one_question_for_all_that_wait(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let w = world(f, "member").await?;
        let mut busy = Agent::new(f, w.kim.id, "Kim's work").await?;
        at_work(f, &w.kim, &mut busy).await?;
        let mut agents = Vec::new();
        for number in 0..4 {
            let agent = Agent::new(f, w.kim.id, &format!("Agent {number}")).await?;
            w.set(f, &w.kim, &as_member(&agent), "member").await?;
            agents.push(agent);
        }
        post(f, &w.kim.cookie, &w.channel, text("Anyone there?"), None).await?;
        for agent in &agents {
            a_wake_waits(f, agent).await?;
        }
        // A statement's place in the code is logged from its second time on.
        one_pass(f).await?;
        let sent = one_pass(f).await?;
        assert!(sent.len() > 4, "control: the log has the pass's statements");
        let asked = sent
            .iter()
            .filter(|line| line.contains("channel_members"))
            .count();
        assert_eq!(asked, 1, "of {} statements", sent.len());
        Ok(())
    }))
    .await
}

// TEST: GW-I-649
/// A person's message may have a key of any words, also a wake's of a channel that its agent isn't in: it is no wake.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_649_a_message_with_a_key_like_a_wake_s_stays(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(pool, None, ONE_SLOT, async |f| {
        let w = world(f, "member").await?;
        let mut busy = Agent::new(f, w.kim.id, "Kim's work").await?;
        at_work(f, &w.kim, &mut busy).await?;
        let analyst = Agent::new(f, w.lee.id, "Analyst").await?;
        let channel = w.channel.replace('-', "");
        let key = format!("{}{channel}:{}:0", "channel-wake:", analyst.uuid.simple());
        let path = format!("/api/v1/conversations/{}/messages", analyst.id);
        let body = Some(json!({"text": "Not a wake."}));
        let (status, answer) =
            call(f, Method::POST, &path, &w.lee.cookie, (body, Some(&key))).await?;
        assert_eq!(status, 202, "{answer}");
        f.gateway.sandboxes().admission_pass_now().await?;
        assert_eq!(queued_wakes(f, &analyst).await?, 1, "the message was taken");
        Ok(())
    }))
    .await
}
