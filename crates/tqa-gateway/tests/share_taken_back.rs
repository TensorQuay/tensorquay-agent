//! GW-I-461: a share taken back reaches the tasks that are already there. Once Kim removes Lee from a workspace, or
//! lowers "Can edit" to "Can view", Lee's tasks on it read and change nothing of it any more: a message is refused in
//! words of its own, a run going ends with its sandbox within 5 s, the task's answer says why, what waited is withdrawn for good (also
//! over a restart, and when the share comes back), an idle or kept sandbox ends and Kim's waiting task gets the files.
//! Lee's other tasks, Lee's own copy, Kim's tasks and a third person's go on, and Lee still reads the task's messages.
//! A share that an earlier release took back, with its sandbox or turn left over, starts nothing either.
//!
//! `share_taken_back_ways.rs` has the turns that start without Lee, the files the gateway itself puts in a workspace, and
//! microVMs. The engine here is a fake: that a real agent's process can't write after its sandbox ended is the engine's.
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use serde_json::json;
use shared_files::{
    CODE, Change, ENDS, Result, World, api, as_task, creates, end_run, gets_sandbox, has_sandbox,
    lifecycle, message, next_turn, none_went_on, passes, reason, sandbox_ends, say, start_run,
    still_runs, task, turns, world,
};
use sqlx::PgPool;
use std::time::Instant;
use support::{Fixture, TestResult, liveness, runtime::expected_turn, stream::Stream};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{ConversationId, Event, ServerFrame};

/// Lee writes to the old task after `change`, with and without an attachment.
async fn lee_s_message_is_refused(pool: PgPool, change: Change) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let uploads = w.folder.join("uploads");
        std::fs::create_dir_all(&uploads)?;
        std::fs::write(uploads.join("list.txt"), "chairs too")?;
        let before = Event::MessageUser {
            text: "the first question about oak".into(),
            attachments: Vec::new(),
            lead_brief: None,
            team_wake: None,
            channel_wake: None,
            origin: None,
        };
        f.gateway
            .events()
            .append(&w.lees, lifecycle(1, before))
            .await?;

        w.take_back(f, change).await?;
        let made = creates(f);
        let mut wrong = Vec::new();
        for attachments in [&[][..], &["uploads/list.txt"][..]] {
            let asked = ("What does the oak table cost now?", attachments);
            let (status, answer) = say(f, &w.lee, &w.lees, asked).await?;
            let code = answer["error"]["code"].as_str().unwrap_or_default();
            // Not `forbidden`: its words send the person to the task's owner, and it is Lee's own task.
            if (status, code) != (403, CODE) {
                wrong.push(format!("with {attachments:?}: {status} {code}"));
            }
        }
        // Nothing was running, and the page says it before Lee writes.
        wrong.extend(reason(f, (&w.lee, &w.lees), Some(CODE)).await?);
        let stored = turns(f, &w.lees, "").await?;
        if stored > 0 {
            wrong.push(format!("{stored} turns stored"));
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        if creates(f) > made {
            wrong.push("a sandbox started".into());
        }
        // What Lee may still read: the task's old messages, and with "Can view" the files.
        let task = format!("/api/v1/conversations/{}", w.lees);
        let path = format!("{task}/events?after=0&limit=10");
        let (status, old) = api(f, &w.lee.cookie, (Method::GET, &path), None).await?;
        if status != 200 || !old.to_string().contains("the first question about oak") {
            wrong.push(format!("the task's old messages: {status} {old}"));
        }
        let files = format!("{task}/files");
        let (status, _) = api(f, &w.lee.cookie, (Method::GET, &files), None).await?;
        let wanted = if matches!(change, Change::Removed) {
            403
        } else {
            200
        };
        if status != wanted {
            wrong.push(format!("the files page: {status}, not {wanted}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_removed_person_s_message_is_refused(pool: PgPool) -> TestResult {
    lee_s_message_is_refused(pool, Change::Removed).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_message_is_refused_once_lowered_to_can_view(pool: PgPool) -> TestResult {
    lee_s_message_is_refused(pool, Change::View).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_message_is_refused_once_lowered_by_email(pool: PgPool) -> TestResult {
    lee_s_message_is_refused(pool, Change::ViewByEmail).await
}

/// Whether the task's open page gets the run's end within [`ENDS`] of `when`. The end is an ordinary `run.cancelled`:
/// a code of its own in the history would be one that an older runtime can't read back. The task's answer says why.
async fn told(stream: &mut Stream, when: Instant) -> bool {
    tokio::time::timeout_at((when + ENDS).into(), async {
        while let Ok((_, frame)) = stream.next().await {
            if matches!(
                frame,
                ServerFrame::Event {
                    event: Event::RunCancelled { .. },
                    ..
                }
            ) {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false)
}

/// The task's latest run event, as its page and the task list read whether it runs.
async fn latest(f: &Fixture, id: &ConversationId) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT lifecycle FROM events WHERE conversation_id = $1::uuid AND lifecycle IS NOT NULL \
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(id.as_str())
    .fetch_optional(&f.pool)
    .await?)
}

/// Lee's run is going when Kim makes `change`.
async fn lee_s_run_ends(pool: PgPool, change: Change) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        let token = f.started_sandbox_token(&w.lees).await?;
        let mut page = f.stream(&w.lees, &w.lee.cookie, 1).await?;
        let tasks = (Method::GET, "/runtime/tasks");
        let (status, _) = as_task(f, &token, tasks.clone(), None).await?;
        assert_eq!(status, 200, "before, its sandbox's token works");

        let when = w.take_back(f, change).await?;
        let made = creates(f);
        let mut wrong = Vec::new();
        // Side by side: each has its 5 s from the change.
        let (ended, told) = tokio::join!(sandbox_ends(f, &w.lees, when), told(&mut page, when));
        if !ended? {
            wrong.push(format!("its sandbox was still there after {ENDS:?}"));
        }
        // Its token opens the routes that put a helper's or a channel's files in the workspace.
        let (status, _) = as_task(f, &token, tasks, None).await?;
        if status != 401 {
            wrong.push(format!("its sandbox's token still answers {status}"));
        }
        if !told {
            wrong.push("the open page wasn't told that the run ended".into());
        }
        wrong.extend(reason(f, (&w.lee, &w.lees), Some(CODE)).await?);
        let last = latest(f, &w.lees).await?;
        if matches!(last.as_deref(), Some("run.started" | "run.resumed")) {
            wrong.push("the task still shows the run as going".into());
        }
        wrong.extend(still_runs(f, &w.lees, Some(&mut runtime)).await?);
        if creates(f) > made {
            wrong.push("the run went on in a new sandbox".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_removed_person_s_run_ends_and_says_why(pool: PgPool) -> TestResult {
    lee_s_run_ends(pool, Change::Removed).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_run_ends_once_lowered_to_can_view(pool: PgPool) -> TestResult {
    lee_s_run_ends(pool, Change::View).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_message_held_behind_the_run_is_withdrawn_for_good(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        message(f, &w.lee, &w.lees, "then change it to 1 EUR").await?;

        w.take_back(f, Change::Removed).await?;
        end_run(&mut runtime, (2, "run-1")).await?;
        let mut wrong = still_runs(f, &w.lees, Some(&mut runtime)).await?;
        f.restart().await?;
        for left in still_runs(f, &w.lees, None).await? {
            wrong.push(format!("after a restart: {left}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// Sam's run has the files; Lee's message waits for them, and Kim's behind Lee's. Lee's turn is the older one, so while
/// it counts it also keeps the files from Kim's own task.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_waiting_for_the_files_is_withdrawn_and_the_owner_s_goes(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let mut sams = f.runtime_for(&w.sams).await?;
        start_run(f, (&w.sams, &mut sams), (1, "run-1")).await?;
        message(f, &w.lee, &w.lees, "change it to 1 EUR").await?;
        message(f, &w.kim, &w.kims, "add the new chairs").await?;
        passes(f).await?;
        assert!(!has_sandbox(f, &w.lees).await?, "it waits for the files");

        w.take_back(f, Change::Removed).await?;
        let mut wrong = Vec::new();
        if !has_sandbox(f, &w.sams).await? {
            wrong.push("Sam's run lost its sandbox".into());
        }
        end_run(&mut sams, (2, "run-1")).await?;
        if !gets_sandbox(f, &w.kims).await? {
            wrong.push("Kim's own task still waits for the files".into());
        } else if expected_turn(&mut f.runtime_of_sandbox(&w.kims).await?)
            .await
            .as_deref()
            != Some("add the new chairs")
        {
            wrong.push("Kim's message didn't reach Kim's task".into());
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        f.restart().await?;
        for left in still_runs(f, &w.lees, None).await? {
            wrong.push(format!("after a restart: {left}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// Kept on by Lee, so nothing but the share taken back ends it, and Kim's message waits for the files.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_kept_sandbox_ends_and_the_owner_s_waiting_task_gets_the_files(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let _runtime = f.runtime_for(&w.lees).await?;
        let path = format!("/api/v1/conversations/{}", w.lees);
        let keep = Some(json!({"pinned": true}));
        let (status, kept) = api(f, &w.lee.cookie, (Method::PATCH, &path), keep).await?;
        assert_eq!(status, 200, "{kept}");
        message(f, &w.kim, &w.kims, "add the new chairs").await?;
        passes(f).await?;
        assert!(!has_sandbox(f, &w.kims).await?, "it waits for the files");

        let when = w.take_back(f, Change::Removed).await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, when).await? {
            wrong.push("Lee's kept sandbox stayed".into());
        }
        if !gets_sandbox(f, &w.kims).await? {
            wrong.push("Kim's task still waits for the files".into());
        } else if expected_turn(&mut f.runtime_of_sandbox(&w.kims).await?)
            .await
            .as_deref()
            != Some("add the new chairs")
        {
            wrong.push("Kim's message didn't reach Kim's task".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// Nobody waits for the files: the idle sandbox ends because Lee may no longer change them.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_an_idle_sandbox_ends_though_nobody_waits(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        let when = w.take_back(f, Change::View).await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, when).await? {
            wrong.push("Lee's idle sandbox stayed".into());
        }
        wrong.extend(still_runs(f, &w.lees, Some(&mut runtime)).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// The run isn't ended while the share is gone, so an old message that goes out later went out because it came back.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_shared_again_the_next_message_works_and_nothing_old_goes(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        message(f, &w.lee, &w.lees, "written before the share went").await?;
        let when = w.take_back(f, Change::Removed).await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, when).await? {
            wrong.push("Lee's sandbox stayed while the share was gone".into());
        }

        w.share_again(f).await?;
        wrong.extend(reason(f, (&w.lee, &w.lees), None).await?);
        let made = creates(f);
        end_run(&mut runtime, (2, "run-1")).await?;
        if let Some(text) = next_turn(&mut runtime).await {
            wrong.push(format!("the old message went out: {text}"));
            // Its run goes by, so it can't hold up what Lee writes now.
            start_run(f, (&w.lees, &mut runtime), (3, "run-2")).await?;
            end_run(&mut runtime, (4, "run-2")).await?;
            f.until_sequence(&w.lees, 4).await?;
        }
        passes(f).await?;
        if creates(f) > made {
            wrong.push("a sandbox started by itself".into());
        }

        message(f, &w.lee, &w.lees, "hello again").await?;
        assert!(gets_sandbox(f, &w.lees).await?, "no sandbox for Lee's task");
        if creates(f) > made {
            runtime = f.runtime_of_sandbox(&w.lees).await?;
        }
        let next = expected_turn(&mut runtime).await;
        if next.as_deref() != Some("hello again") {
            wrong.push(format!("what Lee wrote reached the task as {next:?}"));
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

/// Lee's own copy of the shared files, ready, and a task on it.
async fn own_copy(f: &Fixture, w: &World) -> Result<ConversationId> {
    let fork = format!("/api/v1/workspaces/{}/fork", w.workspace);
    let name = Some(json!({"name": "Lee's copy"}));
    let (status, made) = api(f, &w.lee.cookie, (Method::POST, &fork), name).await?;
    assert_eq!(status, 202, "{made}");
    let copy = made["id"].as_str().ok_or("copy")?.to_owned();
    let path = format!("/api/v1/workspaces/{copy}");
    let started = std::time::Instant::now();
    loop {
        let (_, now) = api(f, &w.lee.cookie, (Method::GET, &path), None).await?;
        if now["state"] == "ready" {
            break;
        }
        assert!(
            started.elapsed() < liveness(),
            "the copy isn't ready: {now}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    task(f, &w.lee, &copy).await
}

// TEST: GW-I-461
/// The controls, green before and after: what Kim's Remove must leave alone.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_lee_s_other_tasks_the_copy_and_the_others_go_on(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let copys = own_copy(f, &w).await?;
        let other = f.conversation(w.lee.id).await?;
        let mut others = f.runtime(&other).await?;
        start_run(f, (&other.id, &mut others), (1, "run-1")).await?;
        message(f, &w.lee, &other.id, "then the summary").await?;
        let mut sams = f.runtime_for(&w.sams).await?;
        start_run(f, (&w.sams, &mut sams), (1, "run-1")).await?;
        message(f, &w.sam, &w.sams, "then the chairs").await?;

        w.take_back(f, Change::Removed).await?;
        passes(f).await?;
        let mut wrong = Vec::new();
        for (person, id) in [(&w.lee, &other.id), (&w.lee, &copys), (&w.sam, &w.sams)] {
            wrong.extend(reason(f, (person, id), None).await?);
        }
        for (id, runtime, held, whose) in [
            (&other.id, &mut others, "then the summary", "Lee's other"),
            (&w.sams, &mut sams, "then the chairs", "Sam's"),
        ] {
            if !has_sandbox(f, id).await? {
                wrong.push(format!("{whose} task lost its sandbox"));
            }
            end_run(runtime, (2, "run-1")).await?;
            let next = expected_turn(runtime).await;
            if next.as_deref() != Some(held) {
                wrong.push(format!("{whose} held message: {next:?}"));
            }
        }
        message(f, &w.lee, &copys, "and in my copy?").await?;
        if !gets_sandbox(f, &copys).await? {
            wrong.push("Lee's own copy got no sandbox".into());
        }
        // Sam's turn goes by, and Kim's task takes the idle files.
        start_run(f, (&w.sams, &mut sams), (3, "run-2")).await?;
        end_run(&mut sams, (4, "run-2")).await?;
        f.until_sequence(&w.sams, 4).await?;
        message(f, &w.kim, &w.kims, "add the new chairs").await?;
        if !gets_sandbox(f, &w.kims).await? {
            wrong.push("Kim's own task got no sandbox".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// A control: "Can edit" said again takes nothing back.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_can_edit_said_again_ends_nothing(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        message(f, &w.lee, &w.lees, "then the chairs").await?;
        w.share_again(f).await?;
        passes(f).await?;
        assert!(has_sandbox(f, &w.lees).await?, "the run lost its sandbox");
        end_run(&mut runtime, (2, "run-1")).await?;
        assert_eq!(
            expected_turn(&mut runtime).await.as_deref(),
            Some("then the chairs")
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// The installation is updated with Lee's share already gone: the sandbox that earlier release left running ends.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_sandbox_an_earlier_release_left_ends_at_the_start(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        w.taken_back_by_an_earlier_release(f).await?;
        f.restart().await?;
        let mut wrong = Vec::new();
        if !sandbox_ends(f, &w.lees, Instant::now()).await? {
            wrong.push("the sandbox went on after the update".into());
        }
        wrong.extend(still_runs(f, &w.lees, None).await?);
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// The share was lowered to "Can view" and nothing more: the sandbox's own worker finds it, without a restart.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_live_sandbox_whose_share_was_only_lowered_ends(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        let lowered = sqlx::query(
            "UPDATE workspace_shares SET access = 'read' WHERE workspace_id = $1::uuid AND user_id = $2",
        )
        .bind(&w.workspace)
        .bind(w.lee.id)
        .execute(&f.pool)
        .await?;
        assert_eq!(lowered.rows_affected(), 1);
        assert!(
            sandbox_ends(f, &w.lees, Instant::now()).await?,
            "the sandbox went on with \"Can view\""
        );
        Ok(())
    }))
    .await
}

/// Lee's sandbox runs and a message waits behind its run. Both end in the transaction that changes the share, so
/// nothing is left to go on when Kim shares it again a moment later, before the worker's own pass has looked.
async fn all_goes_with_the_share(pool: PgPool, change: Change) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        message(f, &w.lee, &w.lees, "written before the share went").await?;
        sqlx::raw_sql(
            "CREATE TABLE gone (what text, at bigint); \
             CREATE FUNCTION note_gone() RETURNS trigger LANGUAGE plpgsql AS $$ \
             BEGIN INSERT INTO gone VALUES (TG_TABLE_NAME, txid_current()); RETURN NULL; END $$; \
             CREATE TRIGGER note_gone AFTER DELETE OR UPDATE ON workspace_shares FOR EACH ROW \
             EXECUTE FUNCTION note_gone(); \
             CREATE TRIGGER note_gone AFTER UPDATE ON idempotency FOR EACH ROW \
             WHEN (NEW.execution_status = 'cancelled') EXECUTE FUNCTION note_gone(); \
             CREATE TRIGGER note_gone AFTER DELETE ON runtime_tokens FOR EACH ROW EXECUTE FUNCTION note_gone()",
        )
        .execute(&f.pool)
        .await?;
        w.take_back(f, change).await?;
        let together: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT t.what FROM gone t JOIN gone s ON s.at = t.at AND s.what = 'workspace_shares' \
             WHERE t.what <> 'workspace_shares' ORDER BY t.what",
        )
        .fetch_all(&f.pool)
        .await?;
        assert_eq!(
            together,
            ["idempotency", "runtime_tokens"],
            "the waiting message's and the token's end, in the share's transaction"
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_the_token_and_what_waits_go_with_the_share(pool: PgPool) -> TestResult {
    all_goes_with_the_share(pool, Change::Removed).await
}

// TEST: GW-I-461
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_the_token_and_what_waits_go_with_can_edit(pool: PgPool) -> TestResult {
    all_goes_with_the_share(pool, Change::View).await
}

// TEST: GW-I-461
/// A run whose sandbox is gone resumes on a new one when the gateway starts: not on files its person lost.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_cut_run_isn_t_resumed_on_a_new_sandbox(pool: PgPool) -> TestResult {
    Box::pin(support::run_restarting(pool, async |f| {
        let w = world(f).await?;
        f.clock.freeze();
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        w.taken_back_by_an_earlier_release(f).await?;
        let lost = f.backend.list().await?.pop().ok_or("sandbox missing")?;
        f.backend.lose(&lost).await?;
        let made = creates(f);
        f.restart().await?;
        let mut wrong = still_runs(f, &w.lees, None).await?;
        if creates(f) > made {
            wrong.push("the cut run got a new sandbox".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-461
/// Only the start itself can refuse this one: its turn was stored while Lee could edit, and nothing withdrew it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_461_a_turn_an_earlier_release_left_waiting_starts_nothing(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut sams = f.runtime_for(&w.sams).await?;
        start_run(f, (&w.sams, &mut sams), (1, "run-1")).await?;
        message(f, &w.lee, &w.lees, "change it to 1 EUR").await?;
        passes(f).await?;
        message(f, &w.kim, &w.kims, "add the new chairs").await?;
        w.taken_back_by_an_earlier_release(f).await?;
        end_run(&mut sams, (2, "run-1")).await?;
        let mut wrong = Vec::new();
        if !gets_sandbox(f, &w.kims).await? {
            wrong.push("Kim's own task still waits for the files".to_owned());
        }
        if f.backend.created(&w.lees).is_some() {
            wrong.push("Lee's old turn got a sandbox".into());
        }
        none_went_on(&wrong);
        Ok(())
    }))
    .await
}

// TEST: GW-I-637
/// The end that the gateway writes into the history says why, for good: the share was taken back in the middle of a run, or
/// before the run of a stored message had begun.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_637_a_run_ended_with_the_share_says_so_in_the_history(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let w = world(f).await?;
        let mut runtime = f.runtime_for(&w.lees).await?;
        start_run(f, (&w.lees, &mut runtime), (1, "run-1")).await?;
        w.take_back(f, Change::Removed).await?;
        let started = Instant::now();
        let end = loop {
            let end: Option<serde_json::Value> = sqlx::query_scalar(
                "SELECT frame->'event' FROM events WHERE conversation_id = $1::uuid \
                 AND lifecycle = 'run.cancelled' ORDER BY seq DESC LIMIT 1",
            )
            .bind(w.lees.as_str())
            .fetch_optional(&f.pool)
            .await?;
            if let Some(end) = end {
                break end;
            }
            if started.elapsed() > liveness() {
                return Err("the run's end was never written".into());
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        assert_eq!(
            end,
            json!({"type": "run.cancelled", "run_id": "run-1", "cause": "workspace_access"})
        );
        Ok(())
    }))
    .await
}
