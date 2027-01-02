//! GW-I-173: a task's first message still waiting for a slot (queued, not held behind a run) is listed as
//! `waiting_for_slot` and can be cancelled by its author or the task's owner. The cancel withdraws the task from the
//! slot queue: open streams re-read the list and see the task leave the queue. Until its slot is granted no sandbox starts
//! for it; after that one still does, finds nothing to do and goes when idle (decided on 24 Dec 2026: a person takes back
//! the message, not the sandbox). A cancel either wins, and the message never goes out, or finds its turn claimed: `409
//! message_sent`.
//! GW-I-674: the list says a message's words and files exactly as they were sent. Until its own send is answered, a page
//! knows its message in the list by them (WEB-U-835).
#[path = "support/files_api.rs"]
mod files_api;
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, ConversationId, Event, SandboxState, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

async fn send(f: &Fixture, cookie: &str, id: &ConversationId, key: &str) -> Result<Value> {
    let response = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(key),
            &json!({"text": key}),
        )
        .await?;
    assert_eq!(response.status(), 202, "{key}");
    let body: Value = response.json().await?;
    assert_eq!(
        body["held"], false,
        "{key} waits for a slot, not behind a run"
    );
    Ok(body)
}

async fn cancel(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    sent: &Value,
) -> Result<(u16, Value)> {
    let path = format!(
        "/api/v1/conversations/{id}/messages/queued/{}",
        sent["message_id"].as_str().ok_or("message id")?
    );
    let response = f
        .client
        .delete(f.url(&path))
        .header("origin", f.origin())
        .header("cookie", cookie)
        .send()
        .await?;
    let status = response.status().as_u16();
    let body = response.json().await.unwrap_or(Value::Null);
    Ok((status, body))
}

async fn listed(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<(String, String)>> {
    let body: Value = f
        .get(
            &format!("/api/v1/conversations/{id}/messages/queued"),
            cookie,
        )
        .await?
        .json()
        .await?;
    Ok(body["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .map(|item| {
            let field = |name: &str| item[name].as_str().unwrap_or_default().to_owned();
            (field("text"), field("state"))
        })
        .collect())
}

async fn status(f: &Fixture, key: &str) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key=$1")
            .bind(key)
            .fetch_one(&f.pool)
            .await?,
    )
}

async fn user_turn(runtime: &mut support::runtime::Runtime) -> Result<String> {
    match runtime.action().await? {
        ClientFrame::UserMessage { text, .. } => Ok(text),
        other => Err(format!("expected a user turn, got {other:?}").into()),
    }
}

/// Reads the stream until it has both re-read the list (`message.queue`) and left the queue (`destroyed`, no queue).
async fn left_the_queue(stream: &mut support::stream::Stream) -> TestResult {
    let (mut queue, mut state) = (false, false);
    for _ in 0..16 {
        match stream.next().await? {
            (None, ServerFrame::MessageQueue { held, .. }) => queue = held.is_empty(),
            (
                None,
                ServerFrame::SessionReady {
                    sandbox,
                    queue: position,
                    ..
                },
            ) => {
                state = sandbox.state == SandboxState::Destroyed && position.is_none();
            }
            _ => {}
        }
        if queue && state {
            return Ok(());
        }
    }
    Err("the stream was not told the task left the queue".into())
}

fn lifecycle(seq: u64, event: Event) -> ServerFrame {
    ServerFrame::Event {
        seq: seq.into(),
        run_id: None,
        step: None,
        ts: "2026-01-01T00:00:00Z".into(),
        event,
    }
}

/// Occupies the only slot with another person's running task.
async fn full_host(f: &Fixture) -> Result<support::runtime::Runtime> {
    let (other, _) = f.member("busy@example.invalid").await?;
    let busy = f.conversation(other.id).await?;
    let mut runtime = f.runtime(&busy).await?;
    runtime
        .send(&lifecycle(
            1,
            Event::RunStarted {
                run_id: "busy".parse()?,
            },
        ))
        .await?;
    f.until_sequence(&busy.id, 1).await?;
    Ok(runtime)
}

// TEST: GW-I-173
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_173_a_first_message_waiting_for_a_slot_is_listed_and_its_cancel_withdraws_the_task(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, "[admission]\nslots=1\nper_user=1", async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut busy = full_host(f).await?;
        let first = f.conversation(owner.id).await?;
        let sent = send(f, &cookie, &first.id, "first").await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        let mut stream = f.stream(&first.id, &cookie, 0).await?;
        assert_eq!(stream.initial, SandboxState::Queued);
        assert_eq!(
            listed(f, &cookie, &first.id).await?,
            [("first".to_owned(), "waiting_for_slot".to_owned())]
        );
        // Someone without access to the task is refused.
        let (_, stranger) = f.member("stranger@example.invalid").await?;
        assert_eq!(cancel(f, &stranger, &first.id, &sent).await?.0, 403);
        assert_eq!(cancel(f, &cookie, &first.id, &sent).await?.0, 204);
        left_the_queue(&mut stream).await?;
        assert_eq!(status(f, "first").await?, "cancelled");
        assert!(listed(f, &cookie, &first.id).await?.is_empty());
        // The task left the slot queue: a later task of the same person gets the next slot, and the cancelled one
        // (earlier, so served first had it stayed) never gets a sandbox.
        let later = f.conversation(owner.id).await?;
        send(f, &cookie, &later.id, "later").await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        let stream = f.stream(&first.id, &cookie, 0).await?;
        assert_eq!(stream.initial, SandboxState::Destroyed);
        // The busy run ends; its idle sandbox makes room for the next waiting task.
        busy.send(&lifecycle(
            2,
            Event::RunCompleted {
                run_id: "busy".parse()?,
            },
        ))
        .await?;
        tokio::time::timeout(support::liveness(), async {
            while f.backend.created(&later.id).is_none() {
                f.gateway.sandboxes().admission_pass_now().await?;
                tokio::task::yield_now().await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await??;
        assert!(
            f.backend.created(&first.id).is_none(),
            "a withdrawn task never starts"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-173
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_173_a_cancel_wins_until_the_message_is_handed_over(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        // Granted: the slot is the task's and its sandbox is starting, the message not sent yet. It is taken back all the
        // same; the sandbox starts and the agent's first turn is the next message.
        let task = f.conversation(owner.id).await?;
        let sent = send(f, &cookie, &task.id, "granted").await?;
        tokio::time::timeout(support::liveness(), async {
            while reservations(f, &task.id).await? == 0 {
                tokio::task::yield_now().await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await??;
        let (code, body) = cancel(f, &cookie, &task.id, &sent).await?;
        assert_eq!(code, 204, "{body}");
        assert_eq!(status(f, "granted").await?, "cancelled");
        let mut runtime = f.runtime(&task).await?;
        send(f, &cookie, &task.id, "next").await?;
        assert_eq!(user_turn(&mut runtime).await?, "next");
        // The runtime has the turn: too late, and the agent gets it.
        let started = f.conversation(owner.id).await?;
        let sent = send(f, &cookie, &started.id, "started").await?;
        let mut runtime = f.runtime(&started).await?;
        assert_eq!(user_turn(&mut runtime).await?, "started");
        let (code, body) = cancel(f, &cookie, &started.id, &sent).await?;
        assert_eq!(
            (code, &body["error"]["code"]),
            (409, &json!("message_sent")),
            "{body}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-173
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_173_a_cancel_racing_the_start_never_cancels_a_message_the_agent_gets(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, "[admission]\nslots=4\nper_user=4", async |f| {
        let (owner, cookie) = f.admin().await?;
        for round in 0..4 {
            let task = f.conversation(owner.id).await?;
            let key = format!("race-{round}");
            let sent = send(f, &cookie, &task.id, &key).await?;
            let (cancelled, runtime) =
                tokio::join!(cancel(f, &cookie, &task.id, &sent), f.runtime(&task));
            let (mut runtime, (code, body)) = (runtime?, cancelled?);
            match code {
                // Won: never sent, so the runtime's first turn is the next message.
                204 => {
                    assert_eq!(status(f, &key).await?, "cancelled");
                    send(f, &cookie, &task.id, &format!("after-{round}")).await?;
                    assert_eq!(user_turn(&mut runtime).await?, format!("after-{round}"));
                }
                // Lost: the agent gets it.
                409 => assert_eq!(user_turn(&mut runtime).await?, key, "{body}"),
                other => return Err(format!("round {round}: {other} {body}").into()),
            }
        }
        Ok(())
    })
    .await
}

/// Whether a session waits for the admission lock (the one `manager::store` takes).
/// The task's slot reservations: 1 once the admission granted it a slot, until its sandbox is gone.
async fn reservations(f: &Fixture, id: &ConversationId) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM sandbox_instances WHERE conversation_id=$1::uuid")
            .bind(id.as_str())
            .fetch_one(&f.pool)
            .await?,
    )
}

/// Whether a grant waits for the task's row (the admission's first lock), having read the queue.
async fn pass_waits(f: &Fixture) -> Result<bool> {
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type='Lock' \
         AND query LIKE 'SELECT state FROM conversations WHERE id=$1 FOR SHARE%'",
    )
    .fetch_one(&f.pool)
    .await?;
    Ok(waiting > 0)
}

// TEST: GW-I-173
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_173_a_pass_that_read_the_queue_before_the_cancel_grants_no_slot(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        // No subnet: every pass admits the task, its create fails and the slot is given back, so it keeps waiting.
        f.backend
            .pool_exhausted
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let task = f.conversation(owner.id).await?;
        let sent = send(f, &cookie, &task.id, "stale").await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        // A pass reads the queue, then waits for the task's row this test holds, before it takes the admission lock. The
        // row is held only with no grant standing: a granted task's worker needs the row too (its runtime token), so
        // its slot would never be given back. Held so, no grant can complete and nothing is left to create.
        let lock = tokio::time::timeout(support::liveness(), async {
            loop {
                while reservations(f, &task.id).await? > 0 {
                    tokio::task::yield_now().await;
                }
                let mut lock = f.pool.begin().await?;
                sqlx::query("SELECT id FROM conversations WHERE id=$1::uuid FOR UPDATE")
                    .bind(task.id.as_str())
                    .execute(&mut *lock)
                    .await?;
                if reservations(f, &task.id).await? == 0 {
                    return Ok::<_, Box<dyn std::error::Error>>(lock);
                }
                lock.rollback().await?;
            }
        })
        .await??;
        let pass = tokio::spawn({
            let manager = f.gateway.sandboxes().clone();
            async move { manager.admission_pass_now().await }
        });
        tokio::time::timeout(support::liveness(), async {
            while !pass_waits(f).await? {
                tokio::task::yield_now().await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await??;
        let creates = f.backend.creates.load(std::sync::atomic::Ordering::SeqCst);
        // The cancel takes the admission lock and commits while that pass waits; its notice waits for the pass to end.
        let cancelled = tokio::join!(cancel(f, &cookie, &task.id, &sent), async {
            tokio::time::timeout(support::liveness(), async {
                while status(f, "stale").await? != "cancelled" {
                    tokio::task::yield_now().await;
                }
                Ok::<_, Box<dyn std::error::Error>>(())
            })
            .await??;
            lock.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        });
        cancelled.1?;
        assert_eq!(cancelled.0?.0, 204);
        pass.await??;
        f.gateway.sandboxes().admission_pass_now().await?;
        left_the_queue(&mut stream).await?;
        assert_eq!(
            f.backend.creates.load(std::sync::atomic::Ordering::SeqCst),
            creates,
            "the pass gave the withdrawn task no slot"
        );
        Ok(())
    })
    .await
}

/// The list's raw items of `id`.
async fn items(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<Value>> {
    let body: Value = f
        .get(
            &format!("/api/v1/conversations/{id}/messages/queued"),
            cookie,
        )
        .await?
        .json()
        .await?;
    Ok(body["items"].as_array().ok_or("items")?.clone())
}

/// Stores message `key`'s frame as the gateway's wake of a lead whose place is `after`, the way `send_turn` stores a
/// real wake (`teams::wake::team`, under the team's owner on the message route).
async fn as_wake(f: &Fixture, key: &str, after: u64) -> TestResult {
    let wake = ClientFrame::UserMessage {
        text: format!(
            "New messages from your helpers since message {after}. Read them with read_reports; end your turn when \
             you are waiting for more."
        ),
        attachments: Vec::new(),
        host_keys: Vec::new(),
        lead_brief: None,
        team_wake: Some(tqa_types::TeamWake { after }),
        channel_wake: None,
        origin: None,
        left_out: None,
    };
    sqlx::query("UPDATE idempotency SET queued_frame=$1 WHERE key=$2")
        .bind(serde_json::to_vec(&wake)?)
        .bind(key)
        .execute(&f.pool)
        .await?;
    Ok(())
}

// TEST: GW-I-298
// The c16j team demo (finding 1): the lead's wake, waiting for a slot, was listed as the person's own message, with
// nothing to tell a client it was the gateway's. The wake is queued under the team's owner on the message route
// (teams::wake::team → send_turn); here its frame is stored as send_turn stores it (`as_wake`), so the list reads what
// a real wake leaves. The list says `team_wake` for it, and nothing for a person's own message.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_298_a_waiting_team_wake_is_listed_as_the_gateways(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "[admission]\nslots=1\nper_user=1", async |f| {
        let (owner, cookie) = f.admin().await?;
        let _busy = full_host(f).await?;
        let lead = f.conversation(owner.id).await?;
        send(f, &cookie, &lead.id, "wake").await?;
        as_wake(f, "wake", 4).await?;
        let own = f.conversation(owner.id).await?;
        send(f, &cookie, &own.id, "own").await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        let listed = items(f, &cookie, &lead.id).await?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["state"], "waiting_for_slot");
        assert_eq!(listed[0]["team_wake"], json!({"after": 4}));
        let listed = items(f, &cookie, &own.id).await?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["text"], "own");
        assert!(
            listed[0].get("team_wake").is_none(),
            "a person's own message is theirs: {listed:?}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-299
// A team's wake is no one's to cancel: cancelled, its key (the reader's place) would replay as cancelled, and the lead
// wouldn't be woken again for the messages that wait. Its DELETE, by the task's owner who is the wake's author, is
// `409 team_turn`; the wake stays queued and listed, and goes out when the slot is free. A person's own message on the
// same host is still theirs to cancel (GW-I-173).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_299_a_waiting_team_wake_cannot_be_cancelled(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, "[admission]\nslots=1\nper_user=1", async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut busy = full_host(f).await?;
        let lead = f.conversation(owner.id).await?;
        let sent = send(f, &cookie, &lead.id, "wake").await?;
        as_wake(f, "wake", 4).await?;
        f.gateway.sandboxes().admission_pass_now().await?;
        let (_, stranger) = f.member("stranger@example.invalid").await?;
        assert_eq!(cancel(f, &stranger, &lead.id, &sent).await?.0, 403);
        let (code, body) = cancel(f, &cookie, &lead.id, &sent).await?;
        assert_eq!(
            (code, &body["error"]["code"]),
            (409, &json!("team_turn")),
            "{body}"
        );
        assert_eq!(status(f, "wake").await?, "queued");
        let listed = items(f, &cookie, &lead.id).await?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["team_wake"], json!({"after": 4}));
        // The busy run ends: the wake goes out as the lead's turn.
        busy.send(&lifecycle(
            2,
            Event::RunCompleted {
                run_id: "busy".parse()?,
            },
        ))
        .await?;
        tokio::time::timeout(support::liveness(), async {
            while f.backend.created(&lead.id).is_none() {
                f.gateway.sandboxes().admission_pass_now().await?;
                tokio::task::yield_now().await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await??;
        let mut runtime = f.runtime(&lead).await?;
        assert!(user_turn(&mut runtime).await?.contains("read_reports"));
        Ok(())
    })
    .await
}

/// A running team of `owner`'s `lead` and one `own_copy` helper whose first turn is stored and waits: what a case sends it stands
/// for that turn. Still `starting`, it would get its lead's brief before any message (GW-I-873), and here it has none.
async fn team_of(
    f: &Fixture,
    owner: uuid::Uuid,
    lead: &ConversationId,
    helper: &ConversationId,
) -> Result<uuid::Uuid> {
    let (team, channel) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    sqlx::query("INSERT INTO channels (id, owner_id, name, rule, kind) VALUES ($1, $2, 'Agent team', 'human', 'agent_team')")
        .bind(channel)
        .bind(owner)
        .execute(&f.pool)
        .await?;
    sqlx::query(
        "INSERT INTO agent_teams (id, channel_id, lead_conversation, owner_id, token_budget, deadline_at) \
         VALUES ($1, $2, $3, $4, 2000000, CURRENT_TIMESTAMP + INTERVAL '2 hours')",
    )
    .bind(team)
    .bind(channel)
    .bind(uuid::Uuid::parse_str(lead.as_str())?)
    .bind(owner)
    .execute(&f.pool)
    .await?;
    sqlx::query(
        "INSERT INTO agent_team_members (conversation_id, team_id, name, role, workspace, state) \
         VALUES ($1, $2, 'tester', 'tester', 'own_copy', 'queued')",
    )
    .bind(uuid::Uuid::parse_str(helper.as_str())?)
    .bind(team)
    .execute(&f.pool)
    .await?;
    Ok(team)
}

/// Renames queued message `key` to the team turn `team_key`, as the gateway stores a wake or a first turn.
async fn as_team_turn(f: &Fixture, key: &str, team_key: &str) -> TestResult {
    sqlx::query("UPDATE idempotency SET key=$1 WHERE key=$2")
        .bind(team_key)
        .bind(key)
        .execute(&f.pool)
        .await?;
    Ok(())
}

/// What the gateway holds for `conversation` and for `team`'s log: its turns (key, status), its sandbox record (phase,
/// and how long after the team ended it was made) and the log's messages (seq, type, to whom). Said when GW-I-312's lead
/// reads a state it shouldn't: main's CI on d1bbc3e57 (22 Nov 2026) read `creating` once after the stop, with
/// nothing in the test sending the lead anything after the stop withdrew it. A passing run holds two lead turns, both
/// cancelled by the stop: the test's wake and the gateway's own (`team-wake:<lead>:0`, for the person's message the
/// log copies), which `teams::wake` stores after it read the team as running; stored after the stop's drop, it would
/// stay queued and take the slot the helper frees.
async fn facts(f: &Fixture, conversation: &ConversationId, team: uuid::Uuid) -> Result<String> {
    let id = uuid::Uuid::parse_str(conversation.as_str())?;
    let turns: Vec<(String, String, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT i.key, i.execution_status, EXTRACT(EPOCH FROM i.created_at - t.ended_at)::float8, \
         EXTRACT(EPOCH FROM i.updated_at - t.ended_at)::float8 FROM idempotency i, agent_teams t \
         WHERE i.conversation_id = $1 AND t.id = $2 ORDER BY i.ordinal",
    )
    .bind(id)
    .bind(team)
    .fetch_all(&f.pool)
    .await?;
    let sandbox: Option<(String, Option<f64>)> = sqlx::query_as(
        "SELECT s.phase, EXTRACT(EPOCH FROM s.created_at - t.ended_at)::float8 FROM sandbox_instances s, agent_teams t \
         WHERE s.conversation_id = $1 AND t.id = $2",
    )
    .bind(id)
    .bind(team)
    .fetch_optional(&f.pool)
    .await?;
    let log: Vec<(i64, String, Option<String>, Option<f64>)> = sqlx::query_as(
        "SELECT m.seq, m.type, m.to_kind, EXTRACT(EPOCH FROM m.created_at - t.ended_at)::float8 FROM channel_messages m \
         JOIN agent_teams t ON t.channel_id = m.channel_id WHERE t.id = $1 ORDER BY m.seq",
    )
    .bind(team)
    .fetch_all(&f.pool)
    .await?;
    Ok(format!(
        "turns (key, status, made and changed in seconds after the team ended) {turns:?}; sandbox (phase, made after \
         the end) {sandbox:?}; team log (seq, type, to, made after the end) {log:?}"
    ))
}

/// Reads the stream until it is told the task left the queue (`destroyed`, no queue).
async fn told_it_left(stream: &mut support::stream::Stream) -> TestResult {
    for _ in 0..16 {
        if let (None, ServerFrame::SessionReady { sandbox, queue, .. }) = stream.next().await?
            && sandbox.state == SandboxState::Destroyed
            && queue.is_none()
        {
            return Ok(());
        }
    }
    Err("the stream was not told the task left the queue".into())
}

// TEST: GW-I-312
// A live check before 17.0: a person's Stop team dropped the lead's waiting wake, but the lead's open page went on
// reading "Waiting for the workspace" until reloaded, as the stop never withdrew the task from the queue (GW-I-173's
// notice); and a helper whose sandbox was starting when its first turn was dropped kept that sandbox, and its lease, up
// for its whole idle time. Here the lead's wake waits for a slot, and the helper's first turn has the only free one,
// its runtime not yet registered. After the stop the lead's open stream is told it left the queue, a stream opened then
// reads no queue, and the helper's sandbox goes without waiting for its readiness bound (30 s, past the test's 10 s).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_312_a_stop_withdraws_the_teams_waiting_turns_and_retires_a_starting_helper(
    pool: PgPool,
) -> TestResult {
    let config = "[agent_teams]\nenabled = true\n[admission]\nslots=2\nper_user=2";
    support::run_configured(pool, None, config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let _busy = full_host(f).await?;
        let (lead, helper) = (
            f.conversation(owner.id).await?,
            f.conversation(owner.id).await?,
        );
        let team = team_of(f, owner.id, &lead.id, &helper.id).await?;
        // The helper's first turn first, so it takes the free slot; the lead's wake waits behind it.
        send(f, &cookie, &helper.id, "start").await?;
        as_team_turn(f, "start", &format!("team-start:{}", helper.id.as_str())).await?;
        send(f, &cookie, &lead.id, "wake").await?;
        let wake = format!("team-wake:{}:4", lead.id.as_str());
        as_team_turn(f, "wake", &wake).await?;
        // The pass starts the helper's sandbox; on a loaded runner the start lands a moment later (CI, 15 Nov: asserted
        // at once, it wasn't there yet), so wait for it, as the lead's wait above does.
        tokio::time::timeout(support::liveness(), async {
            while f.backend.created(&helper.id).is_none() {
                f.gateway.sandboxes().admission_pass_now().await?;
                tokio::task::yield_now().await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await
        .map_err(|_| "the helper's sandbox never started")??;
        let mut stream = f.stream(&lead.id, &cookie, 0).await?;
        assert_eq!(stream.initial, SandboxState::Queued);
        sqlx::query(
            "UPDATE agent_teams SET state = 'stopping', stop_reason = 'stopped' WHERE id = $1",
        )
        .bind(team)
        .execute(&f.pool)
        .await?;
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(status(f, &wake).await?, "cancelled");
        told_it_left(&mut stream).await?;
        let stream = f.stream(&lead.id, &cookie, 0).await?;
        if stream.initial != SandboxState::Destroyed {
            let facts = facts(f, &lead.id, team).await?;
            return Err(format!(
                "the lead reads {:?} after the stop: {facts}",
                stream.initial
            )
            .into());
        }
        assert_eq!(stream.initial_queue, None);
        tokio::time::timeout(support::liveness(), async {
            while f.backend.list_conversations().await?.contains(&helper.id) {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await
        .map_err(|_| "the stopped helper's starting sandbox is still up")??;
        Ok(())
    })
    .await
}

// TEST: GW-I-396
// A brought-back helper's turn still waiting when its team stops goes with the stop, as a first turn does: its key is
// `team-round:<helper>:<round>`, which the stop's drop didn't match (only `team-wake:` and `team-start:`), so the
// helper would have run its round's brief after the team ended. Found reading the stop for GW-I-395 (23 Nov 2026).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_396_a_brought_back_helpers_waiting_turn_goes_with_the_stop(
    pool: PgPool,
) -> TestResult {
    let config = "[agent_teams]\nenabled = true\n[admission]\nslots=2\nper_user=2";
    support::run_configured(pool, None, config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let _busy = full_host(f).await?;
        let (lead, helper) = (
            f.conversation(owner.id).await?,
            f.conversation(owner.id).await?,
        );
        let team = team_of(f, owner.id, &lead.id, &helper.id).await?;
        // Brought back for round 2 and waiting: its turn is stored, not yet run.
        sqlx::query(
            "UPDATE agent_team_members SET state = 'queued', round = 2 WHERE conversation_id = $1",
        )
        .bind(uuid::Uuid::parse_str(helper.id.as_str())?)
        .execute(&f.pool)
        .await?;
        sqlx::query("UPDATE agent_teams SET round = 2 WHERE id = $1")
            .bind(team)
            .execute(&f.pool)
            .await?;
        send(f, &cookie, &helper.id, "round").await?;
        let round = format!("team-round:{}:2", helper.id.as_str());
        as_team_turn(f, "round", &round).await?;
        assert_eq!(status(f, &round).await?, "queued");
        sqlx::query(
            "UPDATE agent_teams SET state = 'stopping', stop_reason = 'stopped' WHERE id = $1",
        )
        .bind(team)
        .execute(&f.pool)
        .await?;
        f.gateway.reconcile_agent_teams_now().await?;
        let ended: String = sqlx::query_scalar("SELECT state FROM agent_teams WHERE id = $1")
            .bind(team)
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(ended, "ended");
        assert_eq!(
            status(f, &round).await?,
            "cancelled",
            "the round's turn goes with the stop"
        );
        Ok(())
    })
    .await
}

/// Holds the waiting statement `like` names until it waits (a test's own lock is what it waits on).
async fn until_waiting(f: &Fixture, like: &str) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname = current_database() \
             AND wait_event_type = 'Lock' AND query LIKE $1)",
        )
        .bind(like)
        .fetch_one(&f.pool)
        .await?
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await
    .map_err(|_| format!("nothing waited at {like}"))?
}

/// The stop's first step, as a person's Stop team or the reconciler takes it.
const STOPPING: &str =
    "UPDATE agent_teams SET state = 'stopping', stop_reason = 'stopped' WHERE id = $1";

// TEST: GW-I-395
// A team's stop waits for a wake being stored, and its drop then finds it. Found by GW-I-312 on main's CI (d1bbc3e57,
// 22 Nov 2026): `teams::wake` read the team as running, the stop then set `stopping` and dropped the lead's queued
// turns, and the wake stored after that drop stayed queued, took the slot the stopped helper freed, and would have
// run the lead after the end. The wake (for the person's message to the helper, which the log copies to the lead) now
// holds the team's row while it is stored; here its key is held by an open transaction, so it waits mid-store.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_395_a_stop_waits_for_a_wake_being_stored_and_its_drop_then_finds_it(
    pool: PgPool,
) -> TestResult {
    let config = "[agent_teams]\nenabled = true\n[admission]\nslots=2\nper_user=2";
    support::run_configured(pool, None, config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let _busy = full_host(f).await?;
        let (lead, helper) = (
            f.conversation(owner.id).await?,
            f.conversation(owner.id).await?,
        );
        let team = team_of(f, owner.id, &lead.id, &helper.id).await?;
        let wake = format!("team-wake:{}:0", lead.id.as_str());
        let mut held = f.pool.begin().await?;
        sqlx::query(
            "INSERT INTO idempotency (key, user_id, route, response_status, response_body) VALUES ($1, $2, 'held', 202, '{}')",
        )
        .bind(&wake)
        .bind(owner.id)
        .execute(&mut *held)
        .await?;
        send(f, &cookie, &helper.id, "start").await?;
        until_waiting(f, "INSERT INTO idempotency%").await?;
        let pool = f.pool.clone();
        let mut stopping = tokio::spawn(async move {
            sqlx::query(STOPPING).bind(team).execute(&pool).await.map(|_| ())
        });
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(500), &mut stopping)
                .await
                .is_err(),
            "the stop went ahead of the wake being stored"
        );
        held.rollback().await?;
        tokio::time::timeout(support::liveness(), stopping).await???;
        f.gateway.reconcile_agent_teams_now().await?;
        let ended: String = sqlx::query_scalar("SELECT state FROM agent_teams WHERE id = $1")
            .bind(team)
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(ended, "ended");
        let stored: Option<String> =
            sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key = $1")
                .bind(&wake)
                .fetch_optional(&f.pool)
                .await?;
        let facts = facts(f, &lead.id, team).await?;
        match stored.as_deref() {
            Some("cancelled") => {}
            None => return Err(format!("the wake was never stored (did its insert give up at the store's lock wait?): {facts}").into()),
            Some(_) => return Err(format!("the wake stored before the stop outlived its drop: {facts}").into()),
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-395
// A wake read while the team ran and stored after its stop began is refused, so an idle lead with its runtime up isn't
// run after the end. Here the wake waits for the lead task's row (every message takes it first), held while the
// stop's first step commits; before, it was stored then and went straight to the lead's runtime.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_395_an_idle_leads_wake_read_before_the_stop_is_refused_after_it(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, "[agent_teams]\nenabled = true", async |f| {
        let (owner, cookie) = f.admin().await?;
        let (lead, helper) = (
            f.conversation(owner.id).await?,
            f.conversation(owner.id).await?,
        );
        let mut runtime = f.runtime(&lead).await?;
        let team = team_of(f, owner.id, &lead.id, &helper.id).await?;
        let mut held = f.pool.begin().await?;
        sqlx::query("SELECT state FROM conversations WHERE id = $1 FOR UPDATE")
            .bind(uuid::Uuid::parse_str(lead.id.as_str())?)
            .execute(&mut *held)
            .await?;
        send(f, &cookie, &helper.id, "start").await?;
        until_waiting(f, "SELECT state FROM conversations WHERE id=$1 FOR UPDATE%").await?;
        sqlx::query(STOPPING).bind(team).execute(&f.pool).await?;
        held.rollback().await?;
        f.gateway.reconcile_agent_teams_now().await?;
        let mut turns = Vec::new();
        while let Some(frame) = runtime
            .try_action(std::time::Duration::from_secs(2))
            .await?
        {
            if let ClientFrame::UserMessage { text, .. } = frame {
                turns.push(text);
            }
        }
        let facts = facts(f, &lead.id, team).await?;
        assert!(
            turns.is_empty(),
            "the lead got {turns:?} after its team's stop began: {facts}"
        );
        let stored: Option<String> =
            sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key = $1")
                .bind(format!("team-wake:{}:0", lead.id.as_str()))
                .fetch_optional(&f.pool)
                .await?;
        assert_eq!(
            stored, None,
            "no wake is stored after the stop began: {facts}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-395
// A wake never waits for its team's row: a team post holds that row while it writes a message to a helper, whose task
// row the wake holds, so a wait could close a cycle. A row held now leaves the wake to the next pass, which sends it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_395_a_wake_never_waits_for_its_teams_row_and_the_next_pass_sends_it(
    pool: PgPool,
) -> TestResult {
    let config = "[agent_teams]\nenabled = true\n[admission]\nslots=2\nper_user=2";
    support::run_configured(pool, None, config, async |f| {
        let (owner, cookie) = f.admin().await?;
        let _busy = full_host(f).await?;
        let (lead, helper) = (
            f.conversation(owner.id).await?,
            f.conversation(owner.id).await?,
        );
        let team = team_of(f, owner.id, &lead.id, &helper.id).await?;
        let wake = format!("team-wake:{}:0", lead.id.as_str());
        let stored = async || -> Result<Option<String>> {
            Ok(
                sqlx::query_scalar("SELECT execution_status FROM idempotency WHERE key = $1")
                    .bind(&wake)
                    .fetch_optional(&f.pool)
                    .await?,
            )
        };
        // The person's message to the helper, copied to the lead: the lead's wake goes, and is taken back, as if the
        // wake had never been sent.
        send(f, &cookie, &helper.id, "start").await?;
        tokio::time::timeout(support::liveness(), async {
            while stored().await?.is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await
        .map_err(|_| "the lead was never woken")??;
        sqlx::query("DELETE FROM idempotency WHERE key = $1")
            .bind(&wake)
            .execute(&f.pool)
            .await?;
        // The team's row held, as a post holds it: the pass neither waits for it nor stores the wake.
        let mut held = f.pool.begin().await?;
        sqlx::query("SELECT state FROM agent_teams WHERE id = $1 FOR UPDATE")
            .bind(team)
            .execute(&mut *held)
            .await?;
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            f.gateway.reconcile_agent_teams_now(),
        )
        .await
        .map_err(|_| "the wake waited for its team's held row")??;
        assert_eq!(
            stored().await?,
            None,
            "no wake while the team's row is held"
        );
        held.rollback().await?;
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(
            stored().await?.as_deref(),
            Some("queued"),
            "the next pass wakes the lead"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-674
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_674_a_waiting_messages_words_are_listed_exactly_as_they_were_sent(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, "[admission]\nslots=1\nper_user=1", async |f| {
        let (_, cookie) = f.admin().await?;
        let _busy = full_host(f).await?;
        let picture = ("picture.png", b"no picture, only its name counts".to_vec());
        let longest = "\u{e4}".repeat(tqa_types::MAX_USER_MESSAGE_BYTES / 2);
        for (case, text, files) in [
            ("blanks at the ends", "  Go on, please. \t", vec![]),
            (
                "line breaks at the ends",
                "\n\nGo on.\nThen stop.\n\n",
                vec![],
            ),
            ("line breaks of another system", "One\r\nTwo\r\n", vec![]),
            ("a command's look", "/clear all of it", vec![]),
            (
                "no text form is changed",
                "e\u{301} \u{e9} \u{1f44d}\u{1f3fd} \u{200b}\u{0}",
                vec![],
            ),
            ("markup and quotes", r#"<b>"it's"</b> & \n {{x}}"#, vec![]),
            (
                "files beside words",
                "See these. ",
                vec![picture.clone(), ("n.txt", b"n".to_vec())],
            ),
            (
                "a file and the page's own words",
                "See what I've attached.",
                vec![picture],
            ),
            ("the longest there is", longest.as_str(), vec![]),
        ] {
            let id = files_api::task_with(f, &cookie, &files).await?;
            let path = format!("/api/v1/conversations/{id}");
            let paths: Vec<String> = files
                .iter()
                .map(|(name, _)| format!("uploads/{name}"))
                .collect();
            let sent = f
                .action(
                    &format!("{path}/messages"),
                    &cookie,
                    Some(&case.replace([' ', '\''], "-")),
                    &json!({"text": text, "attachments": paths}),
                )
                .await?;
            let (status, sent) = files_api::body(sent).await?;
            assert_eq!(status, 202, "{case}: {sent}");
            let list = f.get(&format!("{path}/messages/queued"), &cookie).await?;
            let (_, list) = files_api::body(list).await?;
            let item = &list["items"][0];
            assert_eq!(item["id"], sent["message_id"], "{case}");
            assert_eq!(item["state"], "waiting_for_slot", "{case}");
            assert_eq!(item["text"], text, "{case}");
            assert_eq!(item["attachments"], json!(paths), "{case}");
        }
        Ok(())
    })
    .await
}
