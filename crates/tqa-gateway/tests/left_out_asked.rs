//! What the question before going back counts, and what a program gets that goes on from an earlier point (ADR-0048, sections 4 to
//! 7). Who may, and when it is refused, is in `left_out_rule.rs`.
//! - GW-I-584: how many files changed since.
//! - GW-I-585: usage and the task's changes still count what is left out.
//! - GW-I-594: the route for a program, and for anybody else.
#[path = "support/left_out.rs"]
mod left_out;
#[path = "support/fixture.rs"]
mod support;

use left_out::{
    Result, Seen, event, given, kept, leave_out, part, refusal, route, three_turns, turns,
};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::ConversationId;
use uuid::Uuid;

/// What the question asks before anything is chosen: what a point at `from` would leave out.
async fn would(f: &Fixture, cookie: &str, id: &ConversationId, from: u64) -> Result<Value> {
    let path = format!("/api/v1/conversations/{id}/history/left-out?from={from}");
    let (status, body) = support::call(f, Method::GET, &path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{body}");
    Ok(body)
}

// TEST: GW-I-584
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_584_the_question_counts_the_files_changed_since(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let root = f.backend.mounted(&task.id).ok_or("a workspace folder")?;
        std::fs::write(root.join("report.md"), "one\n")?;
        std::fs::write(root.join("plan.md"), "one\n")?;
        turns(f, &mut runtime, &cookie, &task.id, &["one", "two"]).await?;
        assert_eq!(would(f, &cookie, &task.id, 4).await?["files_changed"], 0);
        // Two were changed since the second message went out, one of them changed back.
        std::fs::write(root.join("report.md"), "two\n")?;
        std::fs::write(root.join("plan.md"), "two\n")?;
        turns(f, &mut runtime, &cookie, &task.id, &["three"]).await?;
        std::fs::write(root.join("plan.md"), "one\n")?;
        let answer = would(f, &cookie, &task.id, 4).await?;
        assert_eq!(
            (&answer["messages"], &answer["files_changed"]),
            (&json!(2), &json!(1))
        );
        // Whoever changed it: a colleague on the same workspace counts too.
        std::fs::write(root.join("theirs.md"), "new\n")?;
        assert_eq!(would(f, &cookie, &task.id, 4).await?["files_changed"], 2);
        Ok(())
    })
    .await
}

// TEST: GW-I-584
/// Without a record of the files from before the point there is no number, and never a wrong one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_584_without_a_record_there_is_no_number(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        // Journaled without a message that the gateway handed over, so nothing was recorded before it.
        for (seq, what) in [
            (
                1,
                json!({"type":"message.user","text":"one","attachments":[]}),
            ),
            (2, json!({"type":"run.started","run_id":"r-1"})),
            (3, json!({"type":"run.completed","run_id":"r-1"})),
        ] {
            runtime.send(&event(seq, &what)?).await?;
        }
        f.until_sequence(&task.id, 3).await?;
        assert_eq!(
            would(f, &cookie, &task.id, 1).await?["files_changed"],
            Value::Null
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-584
/// The record can't be read (a disk that fails): the question loses its number of files, not its number of messages.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_584_a_count_that_fails_leaves_only_itself_out(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, _runtime) = three_turns(f).await?;
        assert_eq!(would(f, &cookie, &id, 4).await?["files_changed"], 0);
        let records: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT workspace_id, id FROM workspace_snapshots WHERE conversation_id=$1",
        )
        .bind(Uuid::parse_str(id.as_str())?)
        .fetch_all(&f.pool)
        .await?;
        assert!(!records.is_empty(), "no record to break");
        for (workspace, record) in records {
            let file = f
                .config_storage_root()
                .join("changes")
                .join(workspace.to_string())
                .join("snapshots")
                .join(format!("{record}.json"));
            std::fs::remove_file(&file)?;
            // A folder in its place: reading it is an error of the disk, not a record that is missing.
            std::fs::create_dir(&file)?;
        }
        assert_eq!(
            would(f, &cookie, &id, 4).await?,
            json!({"messages": 2, "files_changed": null})
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-585
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_585_usage_and_changes_still_count_what_is_left_out(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        let root = f.backend.mounted(&task.id).ok_or("a workspace folder")?;
        turns(f, &mut runtime, &cookie, &task.id, &["one", "two"]).await?;
        std::fs::write(root.join("report.md"), "two\n")?;
        turns(f, &mut runtime, &cookie, &task.id, &["three"]).await?;
        sqlx::query(
            "INSERT INTO usage (id,conversation_id,route,prompt_tokens,completion_tokens,created_at) \
             VALUES ($1,$2,'local',100,10,'2026-01-01T00:00:00Z')",
        )
        .bind(Uuid::now_v7())
        .bind(Uuid::parse_str(task.id.as_str())?)
        .execute(&f.pool)
        .await?;
        let read = async || -> Result<(Value, Value)> {
            let mut both = Vec::new();
            for path in [
                "/api/v1/admin/usage?from=2026-01-01&to=2026-01-01".to_owned(),
                format!("/api/v1/conversations/{}/runs/r-4/changes", task.id),
            ] {
                let (status, body) =
                    support::call(f, Method::GET, &path, &cookie, (None, None)).await?;
                assert_eq!(status, 200, "{path}: {body}");
                both.push(body);
            }
            let changes = both.pop().ok_or("changes")?;
            Ok((both.pop().ok_or("usage")?, changes))
        };
        let before = read().await?;
        assert_eq!(before.0["totals"]["prompt_tokens"], 100, "{}", before.0);
        assert_eq!(before.1["files"][0]["path"], "report.md", "{}", before.1);
        let chosen = leave_out(f, &cookie, &task.id, 4, &Seen::new(9)).await?;
        assert_eq!(chosen.0, 200, "{chosen:?}");
        assert_eq!(read().await?, before);
        Ok(())
    })
    .await
}

/// A program's call with a personal token: no cookie, no origin.
async fn program(
    f: &Fixture,
    token: &str,
    method: Method,
    id: &ConversationId,
    body: &Value,
) -> Result<(u16, Value)> {
    let response = f
        .client
        .request(method.clone(), f.url(&route(id, &method)))
        .bearer_auth(token)
        .json(body)
        .send()
        .await?;
    Ok((response.status().as_u16(), response.json().await?))
}

// TEST: GW-I-594
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_594_a_program_goes_back_and_brings_back_one_part_or_all(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id, mut runtime) = three_turns(f).await?;
        let (status, made) = support::call(
            f,
            Method::POST,
            "/api/v1/tokens",
            &cookie,
            (Some(json!({"name":"script","expires_in_days":1})), None),
        )
        .await?;
        assert_eq!(status, 201, "{status}");
        let token = made["token"].as_str().ok_or("token")?;
        let reads = async || -> Result<Value> {
            let path = format!("/api/v1/conversations/{id}");
            let (status, task) =
                support::call(f, Method::GET, &path, &cookie, (None, None)).await?;
            assert_eq!(status, 200, "{task}");
            Ok(task["left_out"].clone())
        };
        assert_eq!(reads().await?, json!([]), "a task that never had a choice");

        // Two folds: the third turn, and after a fourth the fifth.
        let point = json!({"from":7,"last_seq":9,"left_out":[]});
        let one = program(f, token, Method::PUT, &id, &point).await?;
        assert_eq!((one.0, &one.1["left_out"]), (200, &json!([part(7, 9)])));
        turns(f, &mut runtime, &cookie, &id, &["four", "five"]).await?;
        // The choice is journaled at 10, before the turn that carried it.
        let point = json!({"from":14,"last_seq":16,"left_out":[part(7, 9)]});
        let two = program(f, token, Method::PUT, &id, &point).await?;
        let both = json!([part(7, 9), part(14, 16)]);
        assert_eq!((two.0, &two.1["left_out"]), (200, &both));
        assert_eq!(reads().await?, both);

        let back = json!({"from":7,"last_seq":16,"left_out":both});
        let first = program(f, token, Method::POST, &id, &back).await?;
        let rest = json!([part(14, 16)]);
        assert_eq!(
            (first.0, &first.1["left_out"]),
            (200, &rest),
            "one of the two"
        );
        assert_eq!(
            program(f, token, Method::POST, &id, &back).await?,
            first,
            "asked twice"
        );
        let back = json!({"last_seq":16,"left_out":rest});
        let all = program(f, token, Method::POST, &id, &back).await?;
        assert_eq!((all.0, &all.1["left_out"]), (200, &json!([])));
        assert_eq!(reads().await?, json!([]));
        // Nothing was written into the history by any of it: that is the runtime's, with the next turn.
        let events: i64 =
            sqlx::query_scalar("SELECT count(*) FROM events WHERE conversation_id=$1")
                .bind(Uuid::parse_str(id.as_str())?)
                .fetch_one(&f.pool)
                .await?;
        assert_eq!(events, 16);
        Ok(())
    })
    .await
}

// TEST: GW-I-594
/// Each wrong request says what is wrong and changes nothing; nobody but the task's owner gets anywhere, an administrator
/// included.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_594_wrong_requests_and_other_people_change_nothing(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (_, admin) = f.admin().await?;
        let (owner, cookie) = f.member("ana@example.invalid").await?;
        let (_, other) = f.member("ben@example.invalid").await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        turns(f, &mut runtime, &cookie, &task.id, &["one", "two"]).await?;
        for (why, method, body, status) in [
            (
                "no last event",
                Method::PUT,
                json!({"from":4,"left_out":[]}),
                400,
            ),
            ("no last event", Method::POST, json!({"left_out":[]}), 400),
            (
                "nothing of what it shows",
                Method::PUT,
                json!({"from":4,"last_seq":6}),
                400,
            ),
            (
                "no point",
                Method::PUT,
                json!({"last_seq":6,"left_out":[]}),
                400,
            ),
            (
                "not at a message",
                Method::PUT,
                json!({"from":5,"last_seq":6,"left_out":[]}),
                404,
            ),
            (
                "past the end",
                Method::PUT,
                json!({"from":7,"last_seq":6,"left_out":[]}),
                404,
            ),
        ] {
            let answer = support::call(
                f,
                method.clone(),
                &route(&task.id, &method),
                &cookie,
                (Some(body), None),
            )
            .await?;
            assert_eq!(answer.0, status, "{why}: {answer:?}");
            assert!(!refusal(&answer).1.is_empty(), "{why}: no code");
        }
        for (who, cookie) in [("another person", &other), ("an administrator", &admin)] {
            let path = format!("{}?from=4", route(&task.id, &Method::GET));
            let read = support::call(f, Method::GET, &path, cookie, (None, None)).await?;
            assert_eq!(read.0, 403, "{who} reads what a point would do: {read:?}");
            for method in [Method::PUT, Method::POST] {
                let body = json!({"from":4,"last_seq":6,"left_out":[]});
                let answer = support::call(
                    f,
                    method.clone(),
                    &route(&task.id, &method),
                    cookie,
                    (Some(body), None),
                )
                .await?;
                assert_eq!(
                    answer.0, 403,
                    "{who}, as on the task's other routes: {answer:?}"
                );
            }
        }
        assert_eq!(kept(f, &task.id).await?, Value::Null);
        Ok(())
    })
    .await
}

/// A long paste: its event is over the size that the events' table keeps, which then holds only where it lies.
fn long_paste() -> String {
    let line = "Move this one too.\n";
    line.repeat(tqa_types::MAX_USER_MESSAGE_BYTES / line.len())
}

/// The paste goes to the agent and is answered, its message's event at `at`.
async fn pasted(
    f: &Fixture,
    runtime: &mut Runtime,
    (cookie, id): (&str, &ConversationId),
    at: i64,
) -> TestResult {
    let path = format!("/api/v1/conversations/{id}/messages");
    let text = long_paste();
    let sent = f
        .action(&path, cookie, Some("paste"), &json!({"text": text}))
        .await?;
    assert_eq!(sent.status(), 202);
    assert_eq!(given(f, runtime, id).await?.0, text);
    let outside: bool =
        sqlx::query_scalar("SELECT frame IS NULL FROM events WHERE conversation_id=$1 AND seq=$2")
            .bind(Uuid::parse_str(id.as_str())?)
            .bind(at)
            .fetch_one(&f.pool)
            .await?;
    assert!(outside, "the case needs an event kept as a file");
    Ok(())
}

// TEST: GW-I-594
/// A point at a long paste is one as at any message, also right after its answer: it has gone out, and nothing waits.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_594_a_long_message_is_a_point_too(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        turns(f, &mut runtime, &cookie, &task.id, &["one"]).await?;
        pasted(f, &mut runtime, (&cookie, &task.id), 4).await?;
        let answer = leave_out(f, &cookie, &task.id, 4, &Seen::new(6)).await?;
        assert_eq!(
            (answer.0, &answer.1["left_out"]),
            (200, &json!([part(4, 6)]))
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-594
/// A long paste that is in keeps two parts apart, counts as a message in the question, and an earlier record of the files
/// isn't taken for the later point's.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_594_a_long_message_counts_and_keeps_parts_apart(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        turns(f, &mut runtime, &cookie, &task.id, &["one"]).await?;
        let first = leave_out(f, &cookie, &task.id, 1, &Seen::new(3)).await?;
        assert_eq!(first.0, 200, "{first:?}");
        // The choice's own event is at 4.
        pasted(f, &mut runtime, (&cookie, &task.id), 5).await?;
        // Journaled without a hand-over, so no record of the files was made for it.
        for (seq, what) in [
            (
                8,
                json!({"type":"message.user","text":"three","attachments":[]}),
            ),
            (9, json!({"type":"run.started","run_id":"r-8"})),
            (10, json!({"type":"run.completed","run_id":"r-8"})),
        ] {
            runtime.send(&event(seq, &what)?).await?;
        }
        f.until_sequence(&task.id, 10).await?;
        assert_eq!(
            would(f, &cookie, &task.id, 5).await?,
            json!({"messages": 2, "files_changed": 0})
        );
        assert_eq!(
            would(f, &cookie, &task.id, 8).await?,
            json!({"messages": 1, "files_changed": null})
        );
        let seen = Seen::with(10, json!([part(1, 3)]));
        let two = leave_out(f, &cookie, &task.id, 8, &seen).await?;
        assert_eq!(
            (two.0, &two.1["left_out"]),
            (200, &json!([part(1, 3), part(8, 10)]))
        );
        Ok(())
    })
    .await
}
