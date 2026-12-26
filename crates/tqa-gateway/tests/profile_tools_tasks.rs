//! GW-I-481, the task routes: a profile's `tools` list holds at the gateway, not only in the runtime. The runtime runs
//! on the agent's own ground, and a command in the sandbox can read the runtime's token (SBX-C-005), so leaving a tool
//! out of the run is no refusal: `GET /runtime/tasks` answers only a task whose list has `list_tasks`, and
//! `POST /runtime/tasks/{id}/messages` only one whose list has `send_to_task`. A task without a list has both. The list
//! is the task's own copy, as it is when the call comes: a later edit of the profile changes no task made before it.
//!
//! Every call here is made as a command in the sandbox would make it: the task's token, straight to the route.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, call, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId, TurnOrigin};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);

/// A person with a task that only receives.
struct Person {
    cookie: String,
    target: ConversationId,
    inbox: Runtime,
}

async fn person(f: &Fixture) -> Result<Person> {
    f.admin().await?;
    let (user, cookie) = f.member("owner@example.invalid").await?;
    let target = f
        .gateway
        .create_for_user(user.id, "Sales quotes", "local")
        .await?;
    let inbox = f.runtime(&target).await?;
    Ok(Person {
        cookie,
        target: target.id,
        inbox,
    })
}

/// A profile's body; `None` leaves `tools` out: no list.
fn document(name: &str, tools: Option<&[&str]>) -> Value {
    let mut body = json!({"name": name, "display_name": name, "model_route": "local"});
    if let Some(tools) = tools {
        body["tools"] = json!(tools);
    }
    body
}

async fn profile(f: &Fixture, cookie: &str, body: Value) -> Result<String> {
    let (status, created) = call(
        f,
        Method::POST,
        "/api/v1/profiles",
        cookie,
        (Some(body), None),
    )
    .await?;
    assert_eq!(status, 201, "{created}");
    Ok(created["id"].as_str().ok_or("id")?.to_owned())
}

/// A task made as a person makes it, from `profile` or from none.
async fn task(
    f: &Fixture,
    cookie: &str,
    (title, profile): (&str, Option<&str>),
) -> Result<ConversationId> {
    let mut body = json!({"title": title});
    match profile {
        Some(profile) => body["profile"] = json!(profile),
        None => body["model_route"] = json!("local"),
    }
    let (status, created) = call(
        f,
        Method::POST,
        "/api/v1/conversations",
        cookie,
        (Some(body), Some(title)),
    )
    .await?;
    assert_eq!(status, 201, "{created}");
    Ok(created["id"].as_str().ok_or("id")?.parse()?)
}

fn token(f: &Fixture, id: &ConversationId) -> Result<String> {
    Ok(f.backend
        .token(id)
        .ok_or("no token")?
        .expose_secret()
        .to_owned())
}

/// What the two routes answer a command in `sender`'s sandbox, the list first. A 200 is the route's own answer: the
/// list names the target, the send names it as the one it went to.
async fn answers(
    f: &Fixture,
    person: &Person,
    (sender, key): (&ConversationId, &str),
) -> Result<(u16, u16)> {
    let token = token(f, sender)?;
    let listed = f
        .client
        .get(f.url("/runtime/tasks"))
        .bearer_auth(&token)
        .send()
        .await?;
    let list = listed.status().as_u16();
    let body: Value = listed.json().await?;
    if list == 200 {
        assert!(
            body["tasks"].as_array().is_some_and(|tasks| tasks
                .iter()
                .any(|task| task["id"] == person.target.as_str())),
            "{body}"
        );
    }
    let sent = f
        .client
        .post(f.url(&format!("/runtime/tasks/{}/messages", person.target)))
        .bearer_auth(&token)
        .header("Idempotency-Key", key)
        .json(&json!({"text": format!("Hello from {key}."), "attachments": []}))
        .send()
        .await?;
    Ok((list, sent.status().as_u16()))
}

/// The sender of the target's next turn, if one comes.
async fn arrived(person: &mut Person) -> Result<Option<ConversationId>> {
    match person.inbox.try_action(QUIET).await? {
        None => Ok(None),
        Some(ClientFrame::UserMessage { origin, .. }) => match origin.as_deref() {
            Some(TurnOrigin::Task { task, .. }) => Ok(Some(task.clone())),
            other => Err(format!("expected a task message, got {other:?}").into()),
        },
        Some(other) => Err(format!("expected a turn, got {other:?}").into()),
    }
}

/// A task from a profile with this list, its sandbox running; what the routes answer it, and whether its message came.
async fn with_list(pool: PgPool, tools: Option<&[&str]>, expected: (u16, u16)) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut person = person(f).await?;
        let profile = profile(f, &person.cookie, document("listed", tools)).await?;
        let sender = task(f, &person.cookie, ("Sender", Some(&profile))).await?;
        let runtime = f.runtime_for(&sender).await?;
        assert_eq!(
            runtime.config["profile"].get("tools").cloned(),
            tools.map(|tools| json!(tools)),
            "the list its runtime was given"
        );
        let got = answers(f, &person, (&sender, "k-1")).await?;
        let came = arrived(&mut person).await?;
        assert_eq!(
            (got, came),
            (expected, (expected.1 == 200).then_some(sender)),
            "(list, send), and whose message came, with {tools:?}"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-481
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_a_list_without_the_task_tools_refuses_both(pool: PgPool) -> TestResult {
    with_list(pool, Some(&["shell", "read_file"]), (403, 403)).await
}

// TEST: GW-I-481
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_an_empty_list_refuses_both(pool: PgPool) -> TestResult {
    with_list(pool, Some(&[]), (403, 403)).await
}

// TEST: GW-I-481
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_list_tasks_alone_lists_and_never_sends(pool: PgPool) -> TestResult {
    with_list(pool, Some(&["shell", "list_tasks"]), (200, 403)).await
}

// TEST: GW-I-481
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_send_to_task_alone_sends_and_never_lists(pool: PgPool) -> TestResult {
    with_list(pool, Some(&["shell", "send_to_task"]), (403, 200)).await
}

// TEST: GW-I-481
// A control: a list that names both.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_a_list_with_both_has_both(pool: PgPool) -> TestResult {
    with_list(pool, Some(&["list_tasks", "send_to_task"]), (200, 200)).await
}

// TEST: GW-I-481
// A control: a profile without a list.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_a_profile_without_a_list_has_both(pool: PgPool) -> TestResult {
    with_list(pool, None, (200, 200)).await
}

// TEST: GW-I-481
// A control: no profile at all.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_a_task_without_a_profile_has_both(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut person = person(f).await?;
        let sender = task(f, &person.cookie, ("Plain", None)).await?;
        let _runtime = f.runtime_for(&sender).await?;
        assert_eq!(
            answers(f, &person, (&sender, "k-1")).await?,
            (200, 200),
            "(list, send)"
        );
        assert_eq!(arrived(&mut person).await?, Some(sender));
        Ok(())
    }))
    .await
}

/// A task made from a profile with the list `before`, the profile then edited to `after` while its sandbox runs.
async fn edited(
    pool: PgPool,
    (before, after): (&[&str], &[&str]),
    expected: (u16, u16),
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut person = person(f).await?;
        let profile = profile(f, &person.cookie, document("edited", Some(before))).await?;
        let sender = task(f, &person.cookie, ("Sender", Some(&profile))).await?;
        let _runtime = f.runtime_for(&sender).await?;
        let mut body = document("edited", Some(after));
        body["version"] = json!(1);
        let (status, answer) = call(
            f,
            Method::PUT,
            &format!("/api/v1/profiles/{profile}"),
            &person.cookie,
            (Some(body), None),
        )
        .await?;
        assert_eq!(
            (status, &answer["tools"]),
            (200, &json!(after)),
            "the profile has its new list: {answer}"
        );
        let got = answers(f, &person, (&sender, "k-1")).await?;
        let came = arrived(&mut person).await?;
        assert_eq!(
            (got, came),
            (expected, (expected.1 == 200).then_some(sender)),
            "(list, send), and whose message came: its own copy, {before:?}, counts"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-481
// The profile gets the two tools after the task was made: the task keeps its copy (ADR-0012 point 5), so still neither.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_a_profile_widened_later_gives_an_older_task_nothing(pool: PgPool) -> TestResult {
    edited(
        pool,
        (&["shell"], &["shell", "list_tasks", "send_to_task"]),
        (403, 403),
    )
    .await
}

// TEST: GW-I-481
// The other way round, a control: the run was offered both tools, so both work.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_a_profile_narrowed_later_takes_nothing_from_an_older_task(
    pool: PgPool,
) -> TestResult {
    edited(
        pool,
        (&["shell", "list_tasks", "send_to_task"], &["shell"]),
        (200, 200),
    )
    .await
}

// TEST: GW-I-481
// The task's own copy narrowed while its sandbox runs, which the gateway does when a lead brings a helper back
// (SEC-067): the copy as it is at the call counts, not the one the session was given.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_481_a_task_s_own_copy_narrowed_counts_at_the_next_call(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut person = person(f).await?;
        let tools: &[&str] = &["shell", "list_tasks", "send_to_task"];
        let profile = profile(f, &person.cookie, document("narrowed", Some(tools))).await?;
        let sender = task(f, &person.cookie, ("Sender", Some(&profile))).await?;
        let _runtime = f.runtime_for(&sender).await?;
        assert_eq!(
            answers(f, &person, (&sender, "k-1")).await?,
            (200, 200),
            "before"
        );
        assert_eq!(arrived(&mut person).await?, Some(sender.clone()), "before");
        let changed = sqlx::query(
            "UPDATE conversations SET profile = jsonb_set(profile, '{tools}', '[\"shell\"]') WHERE id = $1",
        )
        .bind(uuid::Uuid::parse_str(sender.as_str())?)
        .execute(&f.pool)
        .await?;
        assert_eq!(changed.rows_affected(), 1);
        assert_eq!(
            answers(f, &person, (&sender, "k-2")).await?,
            (403, 403),
            "(list, send) once narrowed"
        );
        assert_eq!(arrived(&mut person).await?, None, "nothing more came");
        Ok(())
    }))
    .await
}

// TEST: GW-I-625
// The task's own copy can't be read any more (damaged, or written by a newer release): nobody can say which tools it
// allows, so neither route answers. The list named both, so nothing but the unreadable copy refuses them.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_625_a_copy_that_cannot_be_read_allows_nothing(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let mut person = person(f).await?;
        let tools: &[&str] = &["shell", "list_tasks", "send_to_task"];
        let profile = profile(f, &person.cookie, document("unreadable", Some(tools))).await?;
        let sender = task(f, &person.cookie, ("Sender", Some(&profile))).await?;
        let _runtime = f.runtime_for(&sender).await?;
        assert_eq!(
            answers(f, &person, (&sender, "k-1")).await?,
            (200, 200),
            "before"
        );
        assert_eq!(arrived(&mut person).await?, Some(sender.clone()), "before");
        let changed = sqlx::query(
            "UPDATE conversations SET profile = jsonb_set(profile, '{tools}', '\"every one\"') WHERE id = $1",
        )
        .bind(uuid::Uuid::parse_str(sender.as_str())?)
        .execute(&f.pool)
        .await?;
        assert_eq!(changed.rows_affected(), 1);
        let (list, send) = answers(f, &person, (&sender, "k-2")).await?;
        assert!(list >= 400 && send >= 400, "refused: {list}, {send}");
        assert_eq!(arrived(&mut person).await?, None, "nothing more came");
        Ok(())
    }))
    .await
}
