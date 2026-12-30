//! GW-I-598: a file read "only if it's awake" (`if_awake=true`, on a file's preview, its bytes, and a page or a table). On a microVM
//! installation the workspace is read through a sandbox, so showing an old answer's pictures would start one: such a read
//! starts none and takes no place. With a live sandbox, and on Docker, it answers as the same read without it does.
#[path = "support/fixture.rs"]
mod support;

use base64::Engine as _;
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::atomic::Ordering;
use support::{Fixture, TestResult, runtime::Runtime, workspace_link as link};
use tqa_types::{ClientFrame, ConversationId, WorkspaceOp};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\nnot much of a picture";
/// The two reads that take it: a file's preview (its size and version) and its bytes.
const READS: [&str; 2] = ["content", "download"];

fn microvm(slots: u8) -> String {
    format!(
        "[firecracker]\nvmm_image='sha256:{}'\ngateway_address='192.0.2.10'\n[admission]\nslots={slots}\nper_user=1\n",
        "b".repeat(64)
    )
}

/// The read of `path`, `extra` after it.
fn read(id: &ConversationId, which: &str, path: &str, extra: &str) -> String {
    format!("/api/v1/conversations/{id}/files/{which}?path={path}{extra}")
}

fn refused(answer: &link::Answer) -> Result<(u16, String)> {
    let code = answer.json()?["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    Ok((answer.status, code))
}

/// An answer's status, its headers in order, and its body.
type Seen = (u16, Vec<(String, Vec<u8>)>, Vec<u8>);

/// What a program sees of an answer: all of it but the moment it was sent.
fn seen(answer: &link::Answer) -> Seen {
    let mut headers: Vec<(String, Vec<u8>)> = answer
        .headers
        .iter()
        .filter(|(name, _)| name.as_str() != "date")
        .map(|(name, value)| (name.to_string(), value.as_bytes().to_vec()))
        .collect();
    headers.sort();
    (answer.status, headers, answer.body.clone())
}

/// The sandboxes the task has or is getting: 0 or 1.
async fn places(f: &Fixture, id: &ConversationId) -> Result<i64> {
    let count = "SELECT count(*) FROM sandbox_instances WHERE conversation_id=$1::uuid";
    Ok(sqlx::query_scalar(count)
        .bind(id.as_str())
        .fetch_one(&f.pool)
        .await?)
}

async fn upload(f: &Fixture, cookie: &str, id: &ConversationId, name: &str) -> TestResult {
    let sent = f
        .client
        .post(f.url(&format!("/api/v1/conversations/{id}/uploads?name={name}")))
        .header("origin", f.origin())
        .header("cookie", cookie)
        .body(PICTURE)
        .send()
        .await?;
    assert_eq!(sent.status(), 201);
    Ok(())
}

/// Answers the runtime's next read with the picture, taking the uploads the gateway kept first; the uploads' names, and
/// the read as it was asked.
async fn serves(runtime: &mut Runtime) -> Result<(Vec<String>, WorkspaceOp)> {
    let mut taken = Vec::new();
    for _ in 0..16 {
        let ClientFrame::WorkspaceRequest { request_id, op } = runtime.action().await? else {
            continue;
        };
        let answer = match &op {
            WorkspaceOp::List { .. } => json!({"kind": "listing", "items": []}),
            WorkspaceOp::Upload { name, .. } => {
                taken.push(name.clone());
                let size = PICTURE.len();
                json!({"kind": "uploaded", "received": size,
                       "file": {"path": format!("uploads/{name}"), "name": name, "size": size}})
            }
            WorkspaceOp::Read { .. } => {
                let data = base64::engine::general_purpose::STANDARD.encode(PICTURE);
                link::content(&data, PICTURE.len() as u64, true)
            }
            other => return Err(format!("unexpected request {other:?}").into()),
        };
        link::reply(runtime, request_id, &[answer]).await?;
        if matches!(op, WorkspaceOp::Read { .. }) {
            return Ok((taken, op));
        }
    }
    Err("the file was never read".into())
}

// TEST: GW-I-598
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_598_asleep_it_starts_no_sandbox_and_asks_nobody_to_go(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &microvm(1), async |f| {
        let (owner, cookie) = f.admin().await?;
        // The one place is the person's own finished task's: a read that wakes would ask it to go (GW-I-411).
        let idle = f.conversation(owner.id).await?.id;
        let old = f.conversation(owner.id).await?.id;
        let _idle = f.runtime_for(&idle).await?;
        for which in READS {
            let asked = read(&old, which, "chart.png", "&if_awake=true");
            let answer = link::get(f, &asked, &cookie).await??;
            assert_eq!(
                refused(&answer)?,
                (409, "sandbox_not_ready".to_owned()),
                "{which}"
            );
        }
        f.gateway.sandboxes().admission_pass_now().await?;
        assert_eq!((places(f, &old).await?, places(f, &idle).await?), (0, 1));
        assert!(f.backend.created(&old).is_none(), "a sandbox was started");
        assert_eq!(
            f.backend.destroys.load(Ordering::SeqCst),
            0,
            "one was ended for it"
        );
        // The control: the same read without it wakes the task, and the idle one goes for it.
        let woken = link::get(f, &read(&old, "content", "chart.png", ""), &cookie);
        tokio::time::timeout(support::liveness(), async {
            while f.backend.token(&old).is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await?;
        let mut runtime = f.runtime_for(&old).await?;
        serves(&mut runtime).await?;
        assert_eq!(woken.await??.status, 200);
        f.until_released(&idle).await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-598
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_598_awake_it_answers_as_the_plain_read_does(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &microvm(1), async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let mut runtime = f.runtime(&task).await?;
        for which in READS {
            let mut answers = Vec::new();
            for extra in ["", "&if_awake=false", "&if_awake=true"] {
                let asked = link::get(f, &read(&task.id, which, "chart.png", extra), &cookie);
                let (_, op) = serves(&mut runtime).await?;
                let answer = asked.await??;
                assert_eq!(answer.status, 200, "{which}{extra}");
                answers.push((op, seen(&answer)));
            }
            assert_eq!(answers[0], answers[1], "{which}");
            assert_eq!(answers[0], answers[2], "{which}");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-598
/// On Docker the workspace is a folder of the host: there is nothing to wake, with a sandbox or without.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_598_on_docker_it_changes_nothing(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        upload(f, &cookie, &id, "chart.png").await?;
        for which in READS {
            for (path, status) in [("uploads/chart.png", 200), ("uploads/gone.png", 404)] {
                let plain = link::get(f, &read(&id, which, path, ""), &cookie).await??;
                let asked = read(&id, which, path, "&if_awake=true");
                let awake = link::get(f, &asked, &cookie).await??;
                assert_eq!(plain.status, status, "{which} {path}");
                if status == 200 {
                    assert_eq!(seen(&plain), seen(&awake), "{which} {path}");
                } else {
                    assert_eq!(refused(&plain)?, refused(&awake)?, "{which} {path}");
                }
            }
        }
        assert!(f.backend.created(&id).is_none(), "a sandbox was started");
        Ok(())
    })
    .await
}

// TEST: GW-I-598
/// Who may read is asked first, as ever; and the other file routes don't know the word.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_598_who_may_not_read_is_refused_as_before(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &microvm(1), async |f| {
        let (owner, cookie) = f.admin().await?;
        let (reader, readers_cookie) = f.member("reader@example.invalid").await?;
        let id = f.conversation(owner.id).await?.id;
        let workspace: uuid::Uuid =
            sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id=$1::uuid")
                .bind(id.as_str())
                .fetch_one(&f.pool)
                .await?;
        let share = format!("/api/v1/workspaces/{workspace}/shares/{}", reader.id);
        // Another person's task; shared with them, it is only asleep; the share taken back, it is another person's again.
        for (change, status, code) in [
            (None, 403, "forbidden"),
            (Some(Method::PUT), 409, "sandbox_not_ready"),
            (Some(Method::DELETE), 403, "forbidden"),
        ] {
            if let Some(method) = change {
                let access = (method == Method::PUT).then(|| json!({"access": "read"}));
                let (done, _) = support::call(f, method, &share, &cookie, (access, None)).await?;
                assert!((200..300).contains(&done), "{done}");
            }
            for which in READS {
                for extra in ["", "&if_awake=true"] {
                    let asked = read(&id, which, "chart.png", extra);
                    let answer = link::get(f, &asked, &readers_cookie).await??;
                    assert_eq!(
                        refused(&answer)?,
                        (status, code.to_owned()),
                        "{which}{extra}"
                    );
                }
            }
        }
        // A path out of the workspace, and a word that is neither.
        for asked in [
            read(&id, "content", "../secrets.png", "&if_awake=true"),
            read(&id, "download", "%2e%2e/secrets.png", "&if_awake=true"),
            read(&id, "content", "chart.png", "&if_awake=maybe"),
            read(&id, "view", "index.html", "&if_awake=maybe"),
            read(&id, "sheet", "budget.xlsx", "&if_awake=maybe"),
        ] {
            assert_eq!(link::get(f, &asked, &cookie).await??.status, 400, "{asked}");
        }
        // A page and a table that changed while they were open are read again by the page itself.
        for asked in [
            read(&id, "view", "index.html", "&if_awake=true"),
            read(&id, "sheet", "budget.xlsx", "&if_awake=true"),
        ] {
            let answer = link::get(f, &asked, &cookie).await??;
            assert_eq!(
                refused(&answer)?,
                (409, "sandbox_not_ready".to_owned()),
                "{asked}"
            );
        }
        assert_eq!(places(f, &id).await?, 0, "nobody's read started a sandbox");
        Ok(())
    })
    .await
}

// TEST: GW-I-598
/// A picture the person sent, which the gateway keeps while no sandbox runs: looking at the task again wakes nothing and
/// loses nothing, and once a sandbox is there it goes in first and is read.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_598_a_picture_the_person_sent_wakes_nothing_either(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &microvm(1), async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        upload(f, &cookie, &task.id, "photo.png").await?;
        let asked = read(&task.id, "content", "uploads/photo.png", "&if_awake=true");
        let answer = link::get(f, &asked, &cookie).await??;
        assert_eq!(refused(&answer)?, (409, "sandbox_not_ready".to_owned()));
        assert_eq!(places(f, &task.id).await?, 0);
        let mut runtime = f.runtime(&task).await?;
        let pending = link::get(f, &asked, &cookie);
        let (taken, _) = serves(&mut runtime).await?;
        assert_eq!(taken, ["photo.png"], "kept, and stored before the read");
        let shown: Value = pending.await??.json()?;
        assert_eq!(shown["size"], PICTURE.len());
        Ok(())
    })
    .await
}
