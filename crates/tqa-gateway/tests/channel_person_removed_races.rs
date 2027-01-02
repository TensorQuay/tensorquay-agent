//! GW-I-463, in the same instant: what a person or their agent does in a channel while the person is being removed. Let in
//! before the removal and stored after it, it would bring their agent back, or leave a post, or keep a to-do's place for
//! good. And the channel's deletion beside a removal: neither may wait for what the other holds.
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use channel_agent::{Agent, QUIET, WAKE, channel, post, runtime_call, text};
use reqwest::Method;
use same_instant::{until_another_waits, until_this_waits, until_waiting};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use support::{Fixture, TestResult, call};
use tqa_types::{ClientFrame, ConversationId, ErrorCode, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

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
    let path = format!("/api/v1/channels/{channel}/members/user/{}", lee.id);
    let body = Some(json!({"role": "member"}));
    let (status, answer) = call(f, Method::PUT, &path, &kim.cookie, (body, None)).await?;
    assert_eq!(status, 200, "{answer}");
    Ok(World {
        kim,
        lee,
        analyst,
        channel,
    })
}

impl World {
    fn path(&self, rest: &str) -> String {
        format!("/api/v1/channels/{}{rest}", self.channel)
    }

    /// Kim removes Lee.
    async fn remove_lee(&self, f: &Fixture) -> Result<(u16, Value)> {
        let path = self.path(&format!("/members/user/{}", self.lee.id));
        call(f, Method::DELETE, &path, &self.kim.cookie, (None, None)).await
    }

    /// Kim's to-do for one; its seq.
    async fn todo(&self, f: &Fixture) -> Result<u64> {
        let body = json!({"type": "task", "title": "Check", "spec": "the sums", "claims": 1});
        post(f, &self.kim.cookie, &self.channel, body, None).await
    }

    /// How many places on the to-do are taken.
    async fn taken(&self, f: &Fixture, todo: u64) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM channel_claims WHERE channel_id = $1::uuid AND task_seq = $2",
        )
        .bind(&self.channel)
        .bind(i64::try_from(todo)?)
        .fetch_one(&f.pool)
        .await?)
    }
}

/// Holds the channel's row, which the removal waits for first.
async fn hold_channel(pool: &PgPool, channel: &str) -> Result<Transaction<'static, Postgres>> {
    let mut held = pool.begin().await?;
    sqlx::query("SELECT id FROM channels WHERE id = $1::uuid FOR UPDATE")
        .bind(channel)
        .execute(&mut *held)
        .await?;
    Ok(held)
}

/// How the removal takes the channel's row. It is waited for by its words: a pass of the gateway's own may wait for that row
/// too, and counted as the removal it would let `write` go first, as in a failure of 27 December 2026.
const REMOVAL: &str = "SELECT owner_id, state FROM channels WHERE id = $1 FOR UPDATE%";

/// Lee's removal waits for the channel's row, `write` comes behind it, and both go on: what `write` was answered.
async fn behind_the_removal(
    f: &Fixture,
    w: &World,
    write: impl Future<Output = Result<(u16, Value)>>,
) -> Result<(u16, Value)> {
    let held = hold_channel(&f.pool, &w.channel).await?;
    let write = async {
        until_this_waits(&f.pool, REMOVAL).await?;
        write.await
    };
    let release = async {
        until_this_waits(&f.pool, REMOVAL).await?;
        until_another_waits(&f.pool, REMOVAL).await?;
        held.rollback().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let (removed, written, released) = tokio::join!(w.remove_lee(f), write, release);
    released?;
    let (status, answer) = removed?;
    assert_eq!(status, 204, "{answer}");
    written
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_an_agent_added_as_they_are_removed_stays_out(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let second = Agent::new(f, w.lee.id, "Second").await?;
        let path = w.path(&format!("/members/conversation/{}", second.id));
        let body = Some(json!({"role": "member"}));
        let add = call(f, Method::PUT, &path, &w.lee.cookie, (body, None));
        let (status, answer) = behind_the_removal(f, &w, add).await?;
        let theirs: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM channel_members m JOIN conversations c ON c.id = m.conversation_id \
             WHERE m.channel_id = $1::uuid AND c.owner_id = $2",
        )
        .bind(&w.channel)
        .bind(w.lee.id)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!((status, theirs), (404, 0), "{answer}");
        Ok(())
    })
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_post_sent_as_they_are_removed_is_refused(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let path = w.path("/messages");
        let key = Uuid::now_v7().to_string();
        let body = Some(json!({"body": text("One more thing")}));
        let send = call(f, Method::POST, &path, &w.lee.cookie, (body, Some(&key)));
        let (status, answer) = behind_the_removal(f, &w, send).await?;
        let stored: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM channel_messages WHERE channel_id = $1::uuid AND author_id = $2",
        )
        .bind(&w.channel)
        .bind(w.lee.id.to_string())
        .fetch_one(&f.pool)
        .await?;
        assert_eq!((status, stored), (404, 0), "{answer}");
        Ok(())
    })
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_to_do_taken_as_they_are_removed_stays_free(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let w = world(f).await?;
        let todo = w.todo(f).await?;
        let path = w.path(&format!("/tasks/{todo}/claim"));
        let key = Uuid::now_v7().to_string();
        let take = call(f, Method::POST, &path, &w.lee.cookie, (None, Some(&key)));
        let (status, answer) = behind_the_removal(f, &w, take).await?;
        assert_eq!((status, w.taken(f, todo).await?), (404, 0), "{answer}");
        Ok(())
    })
    .await
}

/// The analyst, in a run of Lee's own: its token.
async fn at_work(f: &Fixture, w: &mut World) -> Result<String> {
    let path = format!("/api/v1/conversations/{}/messages", w.analyst.id);
    let key = Uuid::now_v7().to_string();
    let body = Some(json!({"text": "Work on the salaries."}));
    let (status, answer) = call(f, Method::POST, &path, &w.lee.cookie, (body, Some(&key))).await?;
    assert_eq!(status, 202, "{answer}");
    match w.analyst.next(f, WAKE).await? {
        Some(ClientFrame::UserMessage {
            channel_wake: None, ..
        }) => {}
        other => return Err(format!("not Lee's own message: {other:?}").into()),
    }
    w.analyst.start(f).await?;
    w.analyst.token(f)
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_to_do_their_agent_takes_then_stays_free(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut w = world(f).await?;
        let token = at_work(f, &mut w).await?;
        let todo = w.todo(f).await?;
        let path = format!("/runtime/channels/{}/tasks/{todo}/claim", w.channel);
        let take = runtime_call(f, Method::POST, &path, &token, None);
        let (status, answer) = behind_the_removal(f, &w, take).await?;
        assert_eq!((status, w.taken(f, todo).await?), (403, 0), "{answer}");
        Ok(())
    })
    .await
}

// TEST: GW-I-463
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_post_their_agent_sends_then_is_refused(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut w = world(f).await?;
        let token = at_work(f, &mut w).await?;
        let path = format!("/runtime/channels/{}/messages", w.channel);
        let body = Some(json!({"body": text("The sums are right.")}));
        let send = runtime_call(f, Method::POST, &path, &token, body);
        let (status, answer) = behind_the_removal(f, &w, send).await?;
        let stored: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM channel_messages WHERE channel_id = $1::uuid AND author_id = $2",
        )
        .bind(&w.channel)
        .bind(w.analyst.id.as_str())
        .fetch_one(&f.pool)
        .await?;
        assert_eq!((status, stored), (403, 0), "{answer}");
        Ok(())
    })
    .await
}

/// Waits until the channel's wake for the agent is queued behind the only slot.
async fn wake_queued(f: &Fixture, agent: &ConversationId) -> TestResult {
    let started = std::time::Instant::now();
    while sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM idempotency WHERE conversation_id = $1::uuid AND starts_with(key, 'channel-wake:') \
         AND execution_status = 'queued'",
    )
    .bind(agent.as_str())
    .fetch_one(&f.pool)
    .await?
        == 0
    {
        assert!(started.elapsed() < WAKE, "no wake was queued");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Ok(())
}

// TEST: GW-I-463
/// Both withdraw the agent's queued wake, whose row the test holds until both are on their way.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_deleting_the_channel_and_removing_them_never_deadlock(
    pool: PgPool,
) -> TestResult {
    let one_slot = "[admission]\nslots=1";
    Box::pin(support::run_configured(pool, None, one_slot, async |f| {
        let w = world(f).await?;
        // Another task of Kim's has the installation's only slot.
        let mut busy = Agent::new(f, w.kim.id, "Kim's own work").await?;
        let path = format!("/api/v1/conversations/{}/messages", busy.id);
        let key = Uuid::now_v7().to_string();
        let body = Some(json!({"text": "work"}));
        let (status, answer) =
            call(f, Method::POST, &path, &w.kim.cookie, (body, Some(&key))).await?;
        assert_eq!(status, 202, "{answer}");
        assert!(busy.next(f, WAKE).await?.is_some(), "Kim's task has a turn");
        busy.start(f).await?;
        post(f, &w.kim.cookie, &w.channel, text("news"), None).await?;
        wake_queued(f, &w.analyst.id).await?;

        let mut held = f.pool.begin().await?;
        sqlx::query("SELECT key FROM idempotency WHERE conversation_id = $1::uuid FOR UPDATE")
            .bind(w.analyst.id.as_str())
            .execute(&mut *held)
            .await?;
        let path = w.path("");
        let delete = call(f, Method::DELETE, &path, &w.kim.cookie, (None, None));
        let remove = async {
            until_waiting(&f.pool, 1).await?;
            w.remove_lee(f).await
        };
        let release = async {
            until_waiting(&f.pool, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (deleted, removed, released) = tokio::join!(delete, remove, release);
        released?;
        let ((deleted, first), (removed, second)) = (deleted?, removed?);
        assert_eq!((deleted, removed), (204, 404), "{first} {second}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-463
/// A wake handed to their agent just before Lee is removed, then refused by its runtime as busy: the removal withdrew
/// only what was queued, and the refusal puts this one back to wait. It is no longer a wake the agent may get, so its
/// next claim drops it, as the removal would have.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_463_a_wake_given_back_after_they_are_removed_is_dropped(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut w = world(f).await?;
        post(f, &w.kim.cookie, &w.channel, text("news"), None).await?;
        w.analyst.woken(f, &w.channel, 0).await?;
        let (status, answer) = w.remove_lee(f).await?;
        assert_eq!(status, 204, "{answer}");
        // Its runtime refuses the turn as busy, as a real one does while its last run is still ending.
        let busy = ServerFrame::Error {
            seq: None,
            code: ErrorCode::Busy,
            message: "a run is already active".into(),
            retryable: true,
            target: None,
            cause: None,
        };
        w.analyst.runtime.as_mut().ok_or("runtime")?.send(&busy).await?;
        let mut wrong = Vec::new();
        if let Some(turn) = w.analyst.next(f, QUIET).await? {
            wrong.push(format!("the wake came again: {turn:?}"));
        }
        let left: Vec<String> = sqlx::query_scalar(
            "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND starts_with(key, 'channel-wake:')",
        )
        .bind(w.analyst.uuid)
        .fetch_all(&f.pool)
        .await?;
        if !left.is_empty() {
            wrong.push(format!("the wake is still stored: {left:?}"));
        }
        assert!(wrong.is_empty(), "{wrong:?}");
        Ok(())
    }))
    .await
}
