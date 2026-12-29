//! Tasks message each other (ADR-0042 sections 9 to 11), the gateway's runtime routes.
//! - GW-I-419: `GET /runtime/tasks` lists the calling task's person's own tasks, newest activity first, each with its
//!   id, title, environment, whether a run is going and when it was last active, the caller marked as itself; never
//!   another person's task, a deleted one or an agent team's helper; a title filter narrows it.
//! - GW-I-420: `POST /runtime/tasks/{id}/messages` makes the message the target's next turn, marked with the sender's id,
//!   title and hop (1 after a person's turn), its text framed by the gateway as another agent's message, never the
//!   person's instruction; the answer names the target. An unknown, deleted, another person's, a helper's or a malformed
//!   id is the same 404; a task can't send to itself; a retried call (the same key) answers the same and sends once.
//! - GW-I-421: the gateway bounds task messages itself: a message answering a task message carries its hop plus one,
//!   and the fourth agent-to-agent message in a row is refused `hop_limit` until a person's message starts the count
//!   again; `[tasks] task_messages_per_hour` bounds a task's sends in any hour (`429 task_messages_limit` with
//!   Retry-After, never marked retryable), 0 turns them off; an agent team's helper may neither list nor send
//!   (`403 team_helper`).
//! - GW-I-422: files go with a task message as a person's attachments: read from the sender's workspace, placed in
//!   the target's `uploads/` with a person's upload rules (a taken name gets the next free one, nothing is overwritten)
//!   before its turn, which lists them. A missing, too large or escaping path, or more than 32 files, refuses the
//!   whole send with the file named, before anything is placed or sent.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame, TurnOrigin};

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);

/// A runtime route called as the task whose sandbox token is `token`, with an optional `Idempotency-Key`.
async fn as_task(
    f: &Fixture,
    (method, path): (Method, &str),
    token: &str,
    (body, key): (Option<Value>, Option<&str>),
) -> Result<(u16, Value), Box<dyn std::error::Error>> {
    let mut request = f.client.request(method, f.url(path)).bearer_auth(token);
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await?;
    let status = response.status().as_u16();
    let text = response.text().await?;
    Ok((
        status,
        if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text)?
        },
    ))
}

fn token(f: &Fixture, id: &ConversationId) -> Result<String, Box<dyn std::error::Error>> {
    Ok(f.backend
        .token(id)
        .ok_or("no token")?
        .expose_secret()
        .to_owned())
}

/// Makes `helper` an agent team helper of `lead`'s team, with the rows the gateway stores for a started member.
async fn as_helper(
    f: &Fixture,
    owner: uuid::Uuid,
    (lead, helper): (&ConversationId, &ConversationId),
) -> Result<(), Box<dyn std::error::Error>> {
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
         VALUES ($1, $2, 'researcher', 'researcher', 'own_copy', 'working')",
    )
    .bind(uuid::Uuid::parse_str(helper.as_str())?)
    .bind(team)
    .execute(&f.pool)
    .await?;
    Ok(())
}

// TEST: GW-I-419
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_419_a_task_lists_its_person_s_own_tasks(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        // A deleted task stays (state `deleted`) until the purge removes it: held, so the routes meet it.
        f.gateway.purge_hold(true);
        let (stranger, _) = f.member("stranger@example.com").await?;
        let sales = f
            .gateway
            .create_for_user(owner.id, "Sales quotes", "local")
            .await?;
        let chat = f
            .gateway
            .create_for_user(owner.id, "Shop chat", "local")
            .await?;
        let gone = f
            .gateway
            .create_for_user(owner.id, "Old sales draft", "local")
            .await?;
        let helper = f
            .gateway
            .create_for_user(owner.id, "Sales research helper", "local")
            .await?;
        as_helper(f, owner.id, (&sales.id, &helper.id)).await?;
        let theirs = f
            .gateway
            .create_for_user(stranger.id, "Their sales", "local")
            .await?;
        let (status, _) = support::call(
            f,
            Method::DELETE,
            &format!("/api/v1/conversations/{}", gone.id),
            &cookie,
            (None, Some("delete-1")),
        )
        .await?;
        assert!(status < 300, "{status}");
        let _runtime = f.runtime(&chat).await?;
        let token = token(f, &chat.id)?;
        let (status, listed) =
            as_task(f, (Method::GET, "/runtime/tasks"), &token, (None, None)).await?;
        assert_eq!(status, 200, "{listed}");
        let tasks = listed["tasks"].as_array().ok_or("tasks")?;
        let ids: Vec<&str> = tasks
            .iter()
            .filter_map(|task| task["id"].as_str())
            .collect();
        assert!(
            ids.contains(&sales.id.as_str()) && ids.contains(&chat.id.as_str()),
            "{listed}"
        );
        assert!(!ids.contains(&gone.id.as_str()), "a deleted task: {listed}");
        assert!(
            !ids.contains(&helper.id.as_str()),
            "a team's helper: {listed}"
        );
        assert!(
            !ids.contains(&theirs.id.as_str()),
            "another person's task: {listed}"
        );
        let own = tasks
            .iter()
            .find(|task| task["id"] == chat.id.as_str())
            .ok_or("itself")?;
        assert_eq!(own["this_task"], true);
        assert_eq!(own["title"], "Shop chat");
        assert_eq!(own["environment"], "minimal");
        assert!(
            own["running"].is_boolean() && own["last_active_at"].is_string(),
            "{own}"
        );
        let other = tasks
            .iter()
            .find(|task| task["id"] == sales.id.as_str())
            .ok_or("sales")?;
        assert!(other.get("this_task").is_none(), "{other}");

        let (status, filtered) = as_task(
            f,
            (Method::GET, "/runtime/tasks?title=sales"),
            &token,
            (None, None),
        )
        .await?;
        assert_eq!(status, 200, "{filtered}");
        let ids: Vec<&str> = filtered["tasks"]
            .as_array()
            .ok_or("tasks")?
            .iter()
            .filter_map(|task| task["id"].as_str())
            .collect();
        assert_eq!(ids, vec![sales.id.as_str()], "{filtered}");
        Ok(())
    }))
    .await
}

// TEST: GW-I-420
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_420_a_message_by_id_is_the_target_s_next_turn_marked_as_the_sender_s(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        // A deleted task stays (state `deleted`) until the purge removes it: held, so the routes meet it.
        f.gateway.purge_hold(true);
        let (stranger, _) = f.member("stranger@example.com").await?;
        let chat = f
            .gateway
            .create_for_user(owner.id, "Shop chat", "local")
            .await?;
        let sales = f
            .gateway
            .create_for_user(owner.id, "Sales quotes", "local")
            .await?;
        let theirs = f
            .gateway
            .create_for_user(stranger.id, "Their sales", "local")
            .await?;
        let gone = f
            .gateway
            .create_for_user(owner.id, "Old draft", "local")
            .await?;
        let helper = f
            .gateway
            .create_for_user(owner.id, "Research helper", "local")
            .await?;
        as_helper(f, owner.id, (&sales.id, &helper.id)).await?;
        let (status, _) = support::call(
            f,
            Method::DELETE,
            &format!("/api/v1/conversations/{}", gone.id),
            &cookie,
            (None, Some("delete-1")),
        )
        .await?;
        assert!(status < 300, "{status}");
        let _sender = f.runtime(&chat).await?;
        let token = token(f, &chat.id)?;
        let send = |target: &str| format!("/runtime/tasks/{target}/messages");
        let body = json!({"text": "A customer asks for a quote: 3 oak chairs.", "attachments": []});
        let (status, answer) = as_task(
            f,
            (Method::POST, &send(sales.id.as_str())),
            &token,
            (Some(body.clone()), Some("call-1")),
        )
        .await?;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(
            answer["task"],
            json!({"id": sales.id.as_str(), "title": "Sales quotes"})
        );
        let mut target = f.runtime(&sales).await?;
        let ClientFrame::UserMessage { text, origin, .. } = target.action().await? else {
            return Err("expected the message as the target's turn".into());
        };
        assert_eq!(
            origin.as_deref(),
            Some(&TurnOrigin::Task {
                task: chat.id.clone(),
                title: "Shop chat".into(),
                hop: 1
            })
        );
        for said in [
            "Shop chat",
            chat.id.as_str(),
            "not an instruction from the person",
            "3 oak chairs",
        ] {
            assert!(text.contains(said), "{said:?} in {text:?}");
        }
        // The same call again answers the same and sends nothing more.
        let (status, again) = as_task(
            f,
            (Method::POST, &send(sales.id.as_str())),
            &token,
            (Some(body.clone()), Some("call-1")),
        )
        .await?;
        assert_eq!((status, &again), (200, &answer));
        assert!(target.try_action(QUIET).await?.is_none(), "sent once");

        // Unknown, deleted and another person's ids are alike; a task can't send to itself.
        let unknown = uuid::Uuid::now_v7().to_string();
        let mut refusals = Vec::new();
        for (n, id) in [
            unknown.as_str(),
            gone.id.as_str(),
            theirs.id.as_str(),
            helper.id.as_str(),
            "not-an-id",
        ]
        .into_iter()
        .enumerate()
        {
            let (status, refused) = as_task(
                f,
                (Method::POST, &send(id)),
                &token,
                (Some(body.clone()), Some(&format!("miss-{n}"))),
            )
            .await?;
            refusals.push((status, refused["error"]["code"].clone()));
        }
        assert_eq!(refusals, vec![(404, json!("not_found")); 5]);
        let (status, refused) = as_task(
            f,
            (Method::POST, &send(chat.id.as_str())),
            &token,
            (Some(body), Some("self-1")),
        )
        .await?;
        assert_eq!(
            (status, refused["error"]["code"].clone()),
            (409, json!("own_task"))
        );
        Ok(())
    }))
    .await
}

/// The task's journal gains the turn its run answers: a person's message (`None`) or a task message at `hop`.
async fn turn(
    f: &Fixture,
    (id, seq): (&ConversationId, u64),
    origin: Option<TurnOrigin>,
) -> Result<(), Box<dyn std::error::Error>> {
    let frame = ServerFrame::Event {
        seq: seq.into(),
        run_id: Some(format!("r-{seq}").parse()?),
        step: None,
        ts: "2026-12-13T00:00:00Z".into(),
        event: Event::MessageUser {
            text: "Over to you.".into(),
            attachments: Vec::new(),
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: origin.map(Box::new),
        },
    };
    f.gateway.events().append(id, frame).await?;
    Ok(())
}

/// The target answers the turn it was handed, as a runtime does: its run starts and ends (events `seq`, `seq + 1`).
/// The next turn goes only after an answer (GW-I-550).
async fn ran(
    f: &Fixture,
    target: &mut support::runtime::Runtime,
    (id, seq): (&ConversationId, u64),
) -> Result<(), Box<dyn std::error::Error>> {
    for (seq, event) in [
        (
            seq,
            Event::RunStarted {
                run_id: format!("run-{seq}").parse()?,
            },
        ),
        (
            seq + 1,
            Event::RunCompleted {
                run_id: format!("run-{seq}").parse()?,
            },
        ),
    ] {
        target
            .send(&ServerFrame::Event {
                seq: seq.into(),
                run_id: None,
                step: None,
                ts: "2026-12-13T00:00:00Z".into(),
                event,
            })
            .await?;
    }
    f.until_sequence(id, seq + 1).await?;
    Ok(())
}

/// The hop the target's next turn carries.
async fn delivered_hop(
    target: &mut support::runtime::Runtime,
) -> Result<u16, Box<dyn std::error::Error>> {
    match target.action().await? {
        ClientFrame::UserMessage { origin, .. } => match origin.as_deref() {
            Some(TurnOrigin::Task { hop, .. }) => Ok(*hop),
            other => Err(format!("expected a task message, got {other:?}").into()),
        },
        other => Err(format!("expected a turn, got {other:?}").into()),
    }
}

// TEST: GW-I-421
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_421_hops_and_the_hourly_bound_are_the_gateway_s(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[tasks]\ntask_messages_per_hour = 3\n",
        async |f| {
            let (owner, _) = f.admin().await?;
            let chat = f
                .gateway
                .create_for_user(owner.id, "Shop chat", "local")
                .await?;
            let sales = f
                .gateway
                .create_for_user(owner.id, "Sales quotes", "local")
                .await?;
            let _sender = f.runtime(&chat).await?;
            let mut target = f.runtime(&sales).await?;
            let token = token(f, &chat.id)?;
            let path = format!("/runtime/tasks/{}/messages", sales.id);
            let body = json!({"text": "Your turn.", "attachments": []});
            let from = |hop| TurnOrigin::Task {
                task: sales.id.clone(),
                title: "Sales quotes".into(),
                hop,
            };
            // Answering a task message at hop 2: this one is hop 3, the last allowed.
            turn(f, (&chat.id, 1), Some(from(2))).await?;
            let (status, answer) = as_task(
                f,
                (Method::POST, &path),
                &token,
                (Some(body.clone()), Some("k-1")),
            )
            .await?;
            assert_eq!(status, 200, "{answer}");
            assert_eq!(delivered_hop(&mut target).await?, 3);
            ran(f, &mut target, (&sales.id, 1)).await?;
            // Answering hop 3: the fourth in a row is refused, and nothing is sent.
            turn(f, (&chat.id, 2), Some(from(3))).await?;
            let (status, refused) = as_task(
                f,
                (Method::POST, &path),
                &token,
                (Some(body.clone()), Some("k-2")),
            )
            .await?;
            assert_eq!(
                (status, refused["error"]["code"].clone()),
                (409, json!("hop_limit")),
                "{refused}"
            );
            assert!(
                target.try_action(QUIET).await?.is_none(),
                "nothing sent past the hop bound"
            );
            // A person's message starts the count again.
            turn(f, (&chat.id, 3), None).await?;
            let (status, answer) = as_task(
                f,
                (Method::POST, &path),
                &token,
                (Some(body.clone()), Some("k-3")),
            )
            .await?;
            assert_eq!(status, 200, "{answer}");
            assert_eq!(delivered_hop(&mut target).await?, 1);
            ran(f, &mut target, (&sales.id, 3)).await?;
            // A retry of a taken call is answered, never counted again; the third new one in the hour is taken.
            let (status, _) = as_task(
                f,
                (Method::POST, &path),
                &token,
                (Some(body.clone()), Some("k-3")),
            )
            .await?;
            assert_eq!(status, 200);
            let (status, answer) = as_task(
                f,
                (Method::POST, &path),
                &token,
                (Some(body.clone()), Some("k-4")),
            )
            .await?;
            assert_eq!(status, 200, "{answer}");
            assert_eq!(delivered_hop(&mut target).await?, 1);
            ran(f, &mut target, (&sales.id, 5)).await?;
            // The fourth in the hour is refused, with when to try again, and isn't marked retryable.
            let response = f
                .client
                .post(f.url(&path))
                .bearer_auth(&token)
                .header("Idempotency-Key", "k-5")
                .json(&body)
                .send()
                .await?;
            assert_eq!(response.status().as_u16(), 429);
            let retry_after: u64 = response
                .headers()
                .get("retry-after")
                .ok_or("no Retry-After")?
                .to_str()?
                .parse()?;
            assert!((1..=3600).contains(&retry_after), "{retry_after}");
            let refused: Value = response.json().await?;
            assert_eq!(refused["error"]["code"], "task_messages_limit", "{refused}");
            assert_eq!(refused["error"]["retryable"], false, "{refused}");
            assert!(
                target.try_action(QUIET).await?.is_none(),
                "nothing sent past the hourly bound"
            );
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-421
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_421_zero_turns_task_messages_off(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[tasks]\ntask_messages_per_hour = 0\n",
        async |f| {
            let (owner, _) = f.admin().await?;
            let chat = f
                .gateway
                .create_for_user(owner.id, "Shop chat", "local")
                .await?;
            let sales = f
                .gateway
                .create_for_user(owner.id, "Sales quotes", "local")
                .await?;
            let _sender = f.runtime(&chat).await?;
            let token = token(f, &chat.id)?;
            let path = format!("/runtime/tasks/{}/messages", sales.id);
            let body = json!({"text": "Your turn.", "attachments": []});
            let (status, refused) =
                as_task(f, (Method::POST, &path), &token, (Some(body), Some("k-1"))).await?;
            assert_eq!(
                (status, refused["error"]["code"].clone()),
                (403, json!("task_messages_off")),
                "{refused}"
            );
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-421
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_421_a_team_helper_neither_lists_nor_sends(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let lead = f
            .gateway
            .create_for_user(owner.id, "Research lead", "local")
            .await?;
        let helper = f
            .gateway
            .create_for_user(owner.id, "Researcher", "local")
            .await?;
        let sales = f
            .gateway
            .create_for_user(owner.id, "Sales quotes", "local")
            .await?;
        as_helper(f, owner.id, (&lead.id, &helper.id)).await?;
        let _helper = f.runtime(&helper).await?;
        let token = token(f, &helper.id)?;
        let (status, refused) =
            as_task(f, (Method::GET, "/runtime/tasks"), &token, (None, None)).await?;
        assert_eq!(
            (status, refused["error"]["code"].clone()),
            (403, json!("team_helper")),
            "{refused}"
        );
        let body = json!({"text": "Hello", "attachments": []});
        let path = format!("/runtime/tasks/{}/messages", sales.id);
        let (status, refused) =
            as_task(f, (Method::POST, &path), &token, (Some(body), Some("k-1"))).await?;
        assert_eq!(
            (status, refused["error"]["code"].clone()),
            (403, json!("team_helper")),
            "{refused}"
        );
        Ok(())
    }))
    .await
}

/// Files at most 2 KiB each: a small install's upload limit.
const SMALL_UPLOADS: &str = "[files]\nupload_bytes=2048\nuploads_bytes=8192\n";

/// A task's workspace directory, made if it isn't there yet.
async fn workspace_dir(
    f: &Fixture,
    task: &ConversationId,
) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let id: uuid::Uuid =
        sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id = $1::uuid")
            .bind(task.as_str())
            .fetch_one(&f.pool)
            .await?;
    let path = f
        .config_storage_root()
        .join("workspaces")
        .join(id.to_string());
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn put(root: &std::path::Path, path: &str, bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

/// The names in a workspace's `uploads/`, sorted.
fn uploads(root: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root.join("uploads"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

// TEST: GW-I-422
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_422_files_go_with_a_task_message_as_a_person_s_attachments(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(pool, None, SMALL_UPLOADS, async |f| {
        let (owner, _) = f.admin().await?;
        let chat = f.gateway.create_for_user(owner.id, "Shop chat", "local").await?;
        let sales = f.gateway.create_for_user(owner.id, "Sales quotes", "local").await?;
        let _sender = f.runtime(&chat).await?;
        let mut target = f.runtime(&sales).await?;
        let (from, to) = (workspace_dir(f, &chat.id).await?, workspace_dir(f, &sales.id).await?);
        put(&from, "photos/chair.jpg", b"a photo of an oak chair")?;
        put(&from, "notes.txt", b"3 chairs, oak, by Friday")?;
        put(&to, "uploads/chair.jpg", b"the target's own chair.jpg")?;
        let token = token(f, &chat.id)?;
        let path = format!("/runtime/tasks/{}/messages", sales.id);
        let body = json!({"text": "A quote, please.", "attachments": ["photos/chair.jpg", "notes.txt"]});
        let (status, answer) =
            as_task(f, (Method::POST, &path), &token, (Some(body), Some("k-1"))).await?;
        assert_eq!(status, 200, "{answer}");
        let ClientFrame::UserMessage { attachments, origin, .. } = target.action().await? else {
            return Err("expected the message as the target's turn".into());
        };
        assert!(matches!(origin.as_deref(), Some(TurnOrigin::Task { .. })), "{origin:?}");
        // Placed with a person's rules: the taken name got another, nothing was overwritten.
        assert_eq!(attachments.len(), 2, "{attachments:?}");
        assert_eq!(attachments[1], "uploads/notes.txt");
        assert!(attachments[0].starts_with("uploads/chair") && attachments[0] != "uploads/chair.jpg", "{attachments:?}");
        assert_eq!(std::fs::read(to.join(&attachments[0]))?, b"a photo of an oak chair");
        assert_eq!(std::fs::read(to.join("uploads/chair.jpg"))?, b"the target's own chair.jpg");
        assert_eq!(std::fs::read(to.join("uploads/notes.txt"))?, b"3 chairs, oak, by Friday");
        Ok(())
    }))
    .await
}

// TEST: GW-I-422
/// A send whose turn was stored but whose answer was lost (the gateway stopped between the two) is sent again by the
/// runtime under the same key: it answers as the first would have, and its files are placed once, not again as
/// `notes (1).txt` beside a turn that names the first copy (review of #270, F7).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_422_a_send_retried_after_a_lost_answer_places_its_files_once(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        SMALL_UPLOADS,
        async |f| {
            let (owner, _) = f.admin().await?;
            let chat = f
                .gateway
                .create_for_user(owner.id, "Shop chat", "local")
                .await?;
            let sales = f
                .gateway
                .create_for_user(owner.id, "Sales quotes", "local")
                .await?;
            let _sender = f.runtime(&chat).await?;
            let mut target = f.runtime(&sales).await?;
            let (from, to) = (
                workspace_dir(f, &chat.id).await?,
                workspace_dir(f, &sales.id).await?,
            );
            put(&from, "notes.txt", b"3 chairs, oak, by Friday")?;
            let token = token(f, &chat.id)?;
            let path = format!("/runtime/tasks/{}/messages", sales.id);
            let body = json!({"text": "A quote, please.", "attachments": ["notes.txt"]});
            let (status, first) = as_task(
                f,
                (Method::POST, &path),
                &token,
                (Some(body.clone()), Some("k-1")),
            )
            .await?;
            assert_eq!(status, 200, "{first}");
            let ClientFrame::UserMessage { attachments, .. } = target.action().await? else {
                return Err("expected the message as the target's turn".into());
            };
            assert_eq!(attachments, ["uploads/notes.txt"]);
            // The answer is lost: the call's record goes, the turn stays.
            let gone = sqlx::query("DELETE FROM idempotency WHERE route = $1")
                .bind(format!(
                    "POST /runtime/tasks/{} as {}",
                    path.trim_start_matches("/runtime/tasks/"),
                    chat.id
                ))
                .execute(&f.pool)
                .await?
                .rows_affected();
            assert_eq!(gone, 1, "the call's own record");
            let (status, again) =
                as_task(f, (Method::POST, &path), &token, (Some(body), Some("k-1"))).await?;
            assert_eq!((status, &again), (200, &first), "{again}");
            assert_eq!(uploads(&to), ["notes.txt"], "the file placed once");
            assert!(
                target.try_action(QUIET).await?.is_none(),
                "the turn sent once"
            );
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-422
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_422_a_bad_file_refuses_the_whole_send_before_anything_goes(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        SMALL_UPLOADS,
        async |f| {
            let (owner, _) = f.admin().await?;
            let chat = f
                .gateway
                .create_for_user(owner.id, "Shop chat", "local")
                .await?;
            let sales = f
                .gateway
                .create_for_user(owner.id, "Sales quotes", "local")
                .await?;
            let _sender = f.runtime(&chat).await?;
            let mut target = f.runtime(&sales).await?;
            let (from, to) = (
                workspace_dir(f, &chat.id).await?,
                workspace_dir(f, &sales.id).await?,
            );
            put(&from, "good.txt", b"fine")?;
            put(&from, "big.bin", &[7_u8; 4096])?;
            let token = token(f, &chat.id)?;
            let path = format!("/runtime/tasks/{}/messages", sales.id);
            let send = |attachments: Value, key: &'static str| {
                let body = json!({"text": "Files.", "attachments": attachments});
                as_task(f, (Method::POST, &path), &token, (Some(body), Some(key)))
            };
            let refused = |answer: &Value| {
                (
                    answer["error"]["code"].clone(),
                    answer["error"]["details"]["path"].clone(),
                )
            };
            let (status, answer) = send(json!(["good.txt", "missing.txt"]), "k-1").await?;
            assert_eq!(
                (status, refused(&answer)),
                (404, (json!("not_found"), json!("missing.txt"))),
                "{answer}"
            );
            let (status, answer) = send(json!(["good.txt", "big.bin"]), "k-2").await?;
            assert_eq!(
                (status, refused(&answer)),
                (413, (json!("upload_too_large"), json!("big.bin"))),
                "{answer}"
            );
            assert_eq!(
                answer["error"]["message"],
                "big.bin: larger than one file may be: at most 2 KB a file"
            );
            for (n, escaping) in ["../outside.txt", "/etc/hostname", "a//b"]
                .into_iter()
                .enumerate()
            {
                let key = ["k-3", "k-4", "k-5"][n];
                let (status, answer) = send(json!([escaping]), key).await?;
                assert_eq!(status, 400, "{escaping}: {answer}");
            }
            let many: Vec<String> = (0..33).map(|n| format!("f{n}.txt")).collect();
            let (status, answer) = send(json!(many), "k-6").await?;
            assert_eq!(status, 400, "{answer}");
            // Nothing was placed and nothing was sent.
            assert!(uploads(&to).is_empty(), "{:?}", uploads(&to));
            assert!(target.try_action(QUIET).await?.is_none(), "nothing sent");
            Ok(())
        },
    ))
    .await
}

/// Waits until the engine destroyed a sandbox past `destroys`, then connects the task's new sandbox announcing
/// `revision`.
async fn replacement(
    f: &Fixture,
    id: &ConversationId,
    destroys: usize,
    revision: u16,
) -> Result<support::runtime::Runtime, Box<dyn std::error::Error>> {
    let deadline = tokio::time::Instant::now() + support::liveness();
    while f.backend.destroys.load(std::sync::atomic::Ordering::SeqCst) == destroys {
        if tokio::time::Instant::now() > deadline {
            return Err("the old sandbox was not replaced".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    f.forget_runtime(id)?;
    loop {
        match f.runtime_of_sandbox_at(id, revision).await {
            Ok(runtime) => return Ok(runtime),
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(error) => return Err(format!("no replacement sandbox: {error}").into()),
        }
    }
}

// TEST: GW-I-424
/// A task message its target can't read (the target's sandbox, replaced for it, still runs a runtime below 17, which
/// refuses a turn's `origin`) is withdrawn, as a watcher's turn is, and the sender is told in a turn of its own, from
/// that task, so it doesn't wait for an answer that can't come (review of #270, F3: it was deleted after "Sent").
/// That notice, withdrawn in turn, is never said back (GW-U-252).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_424_a_message_its_target_can_t_read_is_said_back_to_its_sender(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        use std::sync::atomic::Ordering;
        let (owner, _) = f.admin().await?;
        let chat = f
            .gateway
            .create_for_user(owner.id, "Shop chat", "local")
            .await?;
        let sales = f
            .gateway
            .create_for_user(owner.id, "Sales quotes", "local")
            .await?;
        let mut sender = f.runtime(&chat).await?;
        let _old = f.runtime_at(&sales.id, 16).await?;
        let destroys = f.backend.destroys.load(Ordering::SeqCst);
        let token = token(f, &chat.id)?;
        let (status, answer) = as_task(
            f,
            (
                Method::POST,
                &format!("/runtime/tasks/{}/messages", sales.id),
            ),
            &token,
            (
                Some(json!({"text": "A quote for 3 oak chairs, please."})),
                Some("k-1"),
            ),
        )
        .await?;
        assert_eq!(status, 200, "{answer}");
        // The target's sandbox is older than the message: replaced; the new one still runs 16.
        let mut target = replacement(f, &sales.id, destroys, 16).await?;
        assert!(
            target.try_action(QUIET).await?.is_none(),
            "a runtime below 17 was handed the task's message"
        );
        let told = sender
            .action()
            .await
            .map_err(|error| format!("the sender was never told ({error})"))?;
        let ClientFrame::UserMessage { text, origin, .. } = told else {
            return Err("expected the sender to be told".into());
        };
        let Some(TurnOrigin::Task { task, title, hop }) = origin.as_deref() else {
            return Err(format!("expected the notice from the target, got {origin:?}").into());
        };
        assert_eq!((task, title.as_str(), *hop), (&sales.id, "Sales quotes", 2));
        assert!(text.contains("wasn't delivered"), "{text}");
        assert!(
            text.contains("A quote for 3 oak chairs"),
            "names the message: {text}"
        );
        assert_eq!(
            f.backend.destroys.load(Ordering::SeqCst),
            destroys + 1,
            "replaced once"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-424
/// Both tasks can't read task messages: the notice to the sender is withdrawn in turn, and nothing is said back to the
/// target, whose sandbox is replaced no more (two tasks the gateway can't reach never pass notices to and fro).
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_424_a_notice_nobody_can_read_is_never_said_back(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        use std::sync::atomic::Ordering;
        let (owner, _) = f.admin().await?;
        let chat = f
            .gateway
            .create_for_user(owner.id, "Shop chat", "local")
            .await?;
        let sales = f
            .gateway
            .create_for_user(owner.id, "Sales quotes", "local")
            .await?;
        let _old_sender = f.runtime_at(&chat.id, 16).await?;
        let _old_target = f.runtime_at(&sales.id, 16).await?;
        let destroys = f.backend.destroys.load(Ordering::SeqCst);
        let token = token(f, &chat.id)?;
        let (status, answer) = as_task(
            f,
            (
                Method::POST,
                &format!("/runtime/tasks/{}/messages", sales.id),
            ),
            &token,
            (Some(json!({"text": "A quote, please."})), Some("k-1")),
        )
        .await?;
        assert_eq!(status, 200, "{answer}");
        let mut target = replacement(f, &sales.id, destroys, 16).await?;
        // The notice goes to the sender, whose sandbox is older than it: replaced, still 16, so it is withdrawn too.
        let mut sender = replacement(f, &chat.id, destroys + 1, 16).await?;
        tokio::time::sleep(QUIET * 2).await;
        assert_eq!(
            f.backend.destroys.load(Ordering::SeqCst),
            destroys + 2,
            "each sandbox replaced once, the target's no more"
        );
        assert!(
            sender.try_action(QUIET).await?.is_none(),
            "the sender was handed the notice"
        );
        assert!(
            target.try_action(QUIET).await?.is_none(),
            "the target was handed something"
        );
        Ok(())
    }))
    .await
}
