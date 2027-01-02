//! What a watcher prints can wait for two reasons, and a workspace's room and a refused run know nothing of each other
//! unless they are told (found by reading on 29 Dec 2026, as the two were put together).
//! - GW-I-727: what waited for room doesn't go behind a refused run once there is some, and what waited behind a refused run
//!   doesn't go into a full workspace.
//! - GW-I-728: what waits is no old answer, and holds no place and no workspace.
//! - GW-I-729: both beside a person's message in one list; each can be cancelled.
//! - GW-I-734: whoever lets them go takes the lock of the places before their rows, as a cancel does.
//! - GW-I-740: whoever throws them away takes the same lock first.
//! - GW-I-754: so does a watcher's stop, which withdraws them.
//! - GW-I-735: a report behind a stopped run waits with those that come after it, while the refusal stands.
//! - GW-I-736: what two watchers printed in turn is one turn for each of them, never one for each line.
//! - GW-I-737: Send them now is refused where a message would be, and loses nothing.
#[path = "support/left_out.rs"]
mod left_out;
#[path = "support/same_instant.rs"]
mod same_instant;
#[path = "support/fixture.rs"]
mod support;

use left_out::{Result, event, send};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, call, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId, TurnOrigin};
use uuid::Uuid;

/// Tasks on Docker with a limit of 1 MiB; old answers are cleaned up each second.
const SMALL: &str = "[workspaces]\nquota_bytes=1048576\n[limits]\nidempotency_purge_seconds=1\n";
/// Longer than one look for room.
const LOOKS: Duration = Duration::from_secs(7);

/// One task with its runtime, its person's cookie and its journal's end.
struct Task<'a> {
    f: &'a Fixture,
    cookie: String,
    id: ConversationId,
    runtime: Runtime,
    seq: u64,
}

impl Task<'_> {
    async fn journal(&mut self, what: Value) -> TestResult {
        self.seq += 1;
        self.runtime.send_live(&event(self.seq, &what)?).await?;
        self.f.until_sequence(&self.id, self.seq).await
    }
    async fn prints(&mut self, line: &str) -> TestResult {
        self.one_prints("w1", line).await
    }
    async fn one_prints(&mut self, watcher: &str, line: &str) -> TestResult {
        self.journal(json!({"type":"watcher.woke","watcher":watcher,"lines":[line],"left_out":0}))
            .await
    }
    /// The next turn's text and whether a person typed it, if one comes within `wait`; its run begins.
    async fn turn(&mut self, wait: Duration) -> Result<Option<(String, bool)>> {
        let Some(ClientFrame::UserMessage { text, origin, .. }) =
            self.runtime.try_action(wait).await?
        else {
            return Ok(None);
        };
        let person = !matches!(origin.as_deref(), Some(TurnOrigin::Watcher { .. }));
        self.journal(json!({"type":"message.user","text":text,"attachments":[],"origin":origin}))
            .await?;
        let run = format!("r-{}", self.seq);
        self.journal(json!({"type":"run.started","run_id":run}))
            .await?;
        Ok(Some((text, person)))
    }
    async fn going(&self) -> Result<String> {
        Ok(sqlx::query_scalar(
            "SELECT frame->'event'->>'run_id' FROM events WHERE conversation_id=$1 AND lifecycle='run.started' ORDER BY seq DESC LIMIT 1",
        )
        .bind(Uuid::parse_str(self.id.as_str())?)
        .fetch_one(&self.f.pool)
        .await?)
    }
    /// The run that goes ends: well, or as its content was refused.
    async fn ends(&mut self, refused: bool) -> TestResult {
        let run = self.going().await?;
        self.journal(if refused {
            json!({"type":"run.failed","run_id":run,"code":"provider_error","reason":"http 400","failure":"refused"})
        } else {
            json!({"type":"run.completed","run_id":run})
        })
        .await
    }
    /// The person stops the run that goes, and its runtime ends it.
    async fn stops(&mut self) -> TestResult {
        let run = self.going().await?;
        let path = format!("/api/v1/conversations/{}/runs/{run}/cancel", self.id);
        let stop = Some("stop");
        let (status, answer) = call(
            self.f,
            Method::POST,
            &path,
            &self.cookie,
            (Some(json!({})), stop),
        )
        .await?;
        assert_eq!(status, 202, "{answer}");
        let Some(ClientFrame::RunCancel { .. }) =
            self.runtime.try_action(support::liveness()).await?
        else {
            return Err("the runtime is never told to stop".into());
        };
        self.journal(json!({"type":"run.cancelled","run_id":run}))
            .await
    }
    /// Whether nobody holds the rows of what waits, for either reason.
    async fn rows_are_free(&self) -> Result<bool> {
        let rows = sqlx::query(
            "SELECT 1 FROM idempotency WHERE conversation_id=$1 AND (execution_status='waiting' \
             OR (execution_status='failed' AND execution_error IS NULL)) FOR UPDATE NOWAIT",
        )
        .bind(Uuid::parse_str(self.id.as_str())?)
        .fetch_all(&self.f.pool)
        .await;
        match rows {
            Ok(rows) => {
                assert!(!rows.is_empty(), "control: something waits");
                Ok(true)
            }
            // `lock_not_available`.
            Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("55P03") => {
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }
    /// Fills the workspace past its limit, or empties it: its files, and the size that the gateway last took, which it takes
    /// anew after each run.
    async fn full(&self, full: bool) -> TestResult {
        let id = Uuid::parse_str(self.id.as_str())?;
        let workspace: Uuid =
            sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id=$1")
                .bind(id)
                .fetch_one(&self.f.pool)
                .await?;
        let folder = self
            .f
            .config_storage_root()
            .join("workspaces")
            .join(workspace.to_string());
        std::fs::create_dir_all(&folder)?;
        let bytes = if full { 4 << 20 } else { 0 };
        std::fs::write(folder.join("big.bin"), vec![7; bytes])?;
        // The gateway measures behind each run, in the background: one that began before the file was written may still put
        // the old size back. So the new one is said until it has stood for a while.
        let bytes = i64::try_from(bytes)?;
        let mut stood = 0;
        while stood < 10 {
            let changed = sqlx::query(
                "UPDATE workspaces SET size_bytes=$2, size_measured_at=CURRENT_TIMESTAMP \
                 WHERE id=$1 AND size_bytes IS DISTINCT FROM $2",
            )
            .bind(workspace)
            .bind(bytes)
            .execute(&self.f.pool)
            .await?;
            stood = if changed.rows_affected() == 0 {
                stood + 1
            } else {
                0
            };
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }
    async fn list(&self) -> Result<Value> {
        let path = format!("/api/v1/conversations/{}/messages/queued", self.id);
        let (status, list) = call(self.f, Method::GET, &path, &self.cookie, (None, None)).await?;
        assert_eq!(status, 200, "{list}");
        Ok(list)
    }
    /// Until the list is as `there` wants it.
    async fn until(&self, what: &str, there: impl Fn(&Value) -> bool) -> Result<Value> {
        let deadline = tokio::time::Instant::now() + support::liveness();
        loop {
            let list = self.list().await?;
            if there(&list) {
                return Ok(list);
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{what}: {list}").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    async fn throws_lines(&self, through: i64) -> Result<(u16, Value)> {
        let path = format!("/api/v1/conversations/{}/watchers/lines/drop", self.id);
        let body = json!({"through": through.to_string()});
        call(
            self.f,
            Method::POST,
            &path,
            &self.cookie,
            (Some(body), None),
        )
        .await
    }
    async fn sends_lines(&self) -> Result<(u16, Value)> {
        let path = format!("/api/v1/conversations/{}/watchers/lines/send", self.id);
        call(
            self.f,
            Method::POST,
            &path,
            &self.cookie,
            (Some(json!({})), None),
        )
        .await
    }
}

/// How many wait behind a refused run.
fn behind(list: &Value) -> i64 {
    list["waiting_lines"]["count"].as_i64().unwrap_or(0)
}
/// How many wait for room.
fn for_room(list: &Value) -> usize {
    let items = list["items"].as_array();
    items.map_or(0, |items| {
        let waits = |item: &&Value| item["cause"] == "workspace_quota";
        items.iter().filter(waits).count()
    })
}

async fn with_task<F>(pool: PgPool, test: F) -> TestResult
where
    F: for<'a> AsyncFnOnce(Task<'a>) -> TestResult,
{
    Box::pin(support::run_configured(pool, None, SMALL, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let runtime = f.runtime(&task).await?;
        test(Task {
            f,
            cookie,
            id: task.id,
            runtime,
            seq: 0,
        })
        .await
    }))
    .await
}

// TEST: GW-I-727
/// A report comes while a run goes and the workspace is full; the run's content is refused. Room again: the report would be
/// refused as well, so it waits on, listed with the others.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_727_what_waited_for_room_doesnt_go_behind_a_refused_run(pool: PgPool) -> TestResult {
    with_task(pool, async |mut task| {
        send(task.f, &task.cookie, &task.id, "Look at this").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.full(true).await?;
        task.prints("one").await?;
        task.until("it waits for room", |list| for_room(list) == 1)
            .await?;
        task.ends(true).await?;
        task.full(false).await?;
        if let Some((text, _)) = task.turn(LOOKS).await? {
            return Err(format!("started into the same refusal: {text}").into());
        }
        let list = task
            .until("it waits behind the refusal", |list| behind(list) == 1)
            .await?;
        assert_eq!(for_room(&list), 0, "{list}");
        Ok(())
    })
    .await
}

// TEST: GW-I-727
/// Reports wait behind a refused run, and the workspace fills up. After a run that ends well they wait for room, and go once
/// there is some; a person's Send them now goes at once, as their message does.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_727_what_waited_behind_a_refusal_doesnt_go_into_a_full_workspace(
    pool: PgPool,
) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        task.prints("two").await?;
        task.until("it waits", |list| behind(list) == 1).await?;
        send(task.f, &task.cookie, &task.id, "Go on").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.full(true).await?;
        task.ends(false).await?;
        if let Some((text, _)) = task.turn(LOOKS).await? {
            return Err(format!("a turn in a full workspace: {text}").into());
        }
        let list = task
            .until("it waits for room", |list| for_room(list) == 1)
            .await?;
        assert_eq!(behind(&list), 0, "{list}");
        task.full(false).await?;
        let (text, person) = task.turn(support::liveness()).await?.ok_or("lost")?;
        assert!(text.contains("two") && !person, "{text}");

        task.ends(true).await?;
        task.prints("three").await?;
        task.until("it waits", |list| behind(list) == 1).await?;
        task.full(true).await?;
        assert_eq!(task.sends_lines().await?.0, 204);
        let (text, _) = task
            .turn(support::liveness())
            .await?
            .ok_or("a person's word waits")?;
        assert!(text.contains("three"), "{text}");
        Ok(())
    })
    .await
}

// TEST: GW-I-728
/// A day later it still waits: the clean-up takes answers, not what nobody has answered. And another task on the same workspace
/// isn't kept waiting for it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_728_what_waits_is_no_old_answer_and_holds_nothing(pool: PgPool) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        task.prints("two").await?;
        task.until("it waits", |list| behind(list) == 1).await?;
        sqlx::query("UPDATE idempotency SET created_at=created_at-interval '40 days', updated_at=updated_at-interval '40 days'")
            .execute(&task.f.pool)
            .await?;
        // The answered report's own row goes, which shows that the clean-up ran.
        let rows = async || -> Result<i64> {
            Ok(sqlx::query_scalar("SELECT count(*) FROM idempotency WHERE conversation_id=$1")
                .bind(Uuid::parse_str(task.id.as_str())?)
                .fetch_one(&task.f.pool)
                .await?)
        };
        let deadline = tokio::time::Instant::now() + support::liveness();
        while rows().await? > 1 {
            assert!(tokio::time::Instant::now() < deadline, "the clean-up never ran");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(behind(&task.list().await?), 1);
        // The other task's message is newer than what waits here, and is given the workspace.
        let workspace: Uuid = sqlx::query_scalar("SELECT workspace_id FROM conversations WHERE id=$1")
            .bind(Uuid::parse_str(task.id.as_str())?)
            .fetch_one(&task.f.pool)
            .await?;
        let body = json!({"title": "Beside", "model_route": "local", "workspace_id": workspace});
        let (status, other) = call(task.f, Method::POST, "/api/v1/conversations", &task.cookie, (Some(body), Some("beside"))).await?;
        assert_eq!(status, 201, "{other}");
        let other: ConversationId = other["id"].as_str().ok_or("id")?.parse()?;
        send(task.f, &task.cookie, &other, "Mine").await?;
        let deadline = tokio::time::Instant::now() + support::liveness();
        while task.f.backend.live_token(&other).await?.is_none() {
            assert!(tokio::time::Instant::now() < deadline, "it waits behind a report that waits");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let mut runtime = task.f.runtime_of_sandbox(&other).await?;
        let Some(ClientFrame::UserMessage { text, .. }) = runtime.try_action(support::liveness()).await? else {
            return Err("the other task waits behind a report that waits".into());
        };
        assert_eq!(text, "Mine");
        Ok(())
    })
    .await
}

// TEST: GW-I-729
/// All three at once: a person's message behind the run, a report that waits for room, and one behind the refusal before.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_729_both_waits_and_a_persons_message_in_one_list(pool: PgPool) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        task.prints("two").await?;
        task.until("it waits", |list| behind(list) == 1).await?;
        send(task.f, &task.cookie, &task.id, "Look").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        send(task.f, &task.cookie, &task.id, "And be short").await?;
        task.full(true).await?;
        task.prints("three").await?;
        let list = task
            .until("all three", |list| for_room(list) == 1 && behind(list) == 1)
            .await?;
        let items = list["items"].as_array().ok_or("items")?;
        let states: Vec<_> = items.iter().map(|item| item["state"].as_str()).collect();
        assert_eq!(states, [Some("held"), Some("held")], "{list}");
        assert_eq!(items[0]["text"], "And be short");
        assert!(
            items[1]["text"]
                .as_str()
                .is_some_and(|text| text.contains("three"))
        );
        let two = &list["waiting_lines"]["items"][0];
        assert!(
            two["text"]
                .as_str()
                .is_some_and(|text| text.contains("two")),
            "{list}"
        );
        assert_eq!(
            list["seq"],
            json!(task.seq),
            "read in one look with the journal"
        );
        for item in [two, &items[1]] {
            let id = item["id"].as_str().ok_or("id")?;
            let path = format!("/api/v1/conversations/{}/messages/queued/{id}", task.id);
            let (status, answer) =
                call(task.f, Method::DELETE, &path, &task.cookie, (None, None)).await?;
            assert_eq!(status, 204, "{answer}");
        }
        let left = task.list().await?;
        assert_eq!((for_room(&left), behind(&left)), (0, 0), "{left}");
        assert_eq!(left["items"].as_array().map(Vec::len), Some(1), "{left}");
        Ok(())
    })
    .await
}

// TEST: GW-I-734
/// A cancel takes the lock of the places first and the message's row then. Send them now, and the look for room, wait for
/// that lock without holding a row, or the two would wait for each other, and everybody's messages behind them.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_734_what_lets_them_go_takes_no_row_before_the_lock_of_the_places(
    pool: PgPool,
) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        task.prints("two").await?;
        task.until("it waits", |list| behind(list) == 1).await?;
        let places = same_instant::hold_places(&task.f.pool).await?;
        let looked = async {
            same_instant::until_a_task_waits_for_its_place(&task.f.pool).await?;
            let free = task.rows_are_free().await;
            places.rollback().await?;
            free
        };
        let (sent, free) = tokio::join!(task.sends_lines(), looked);
        assert_eq!(sent?.0, 204);
        assert!(
            free?,
            "Send them now holds the reports while it waits for a place"
        );

        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.full(true).await?;
        task.prints("three").await?;
        task.until("it waits for room", |list| for_room(list) == 1)
            .await?;
        task.ends(true).await?;
        let places = same_instant::hold_places(&task.f.pool).await?;
        task.full(false).await?;
        same_instant::until_a_task_waits_for_its_place(&task.f.pool).await?;
        let free = task.rows_are_free().await?;
        places.rollback().await?;
        assert!(
            free,
            "the look for room holds the reports while it waits for a place"
        );
        task.until("it waits behind the refusal", |list| behind(list) == 1)
            .await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-740
/// Throwing them away takes that lock before a row, too: it took the rows in no order of its own, and letting them go takes
/// them the newest first, so the two could wait for each other, and one of them was ended with an error.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_740_throwing_them_away_takes_no_row_before_the_lock_of_the_places(
    pool: PgPool,
) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        task.prints("two").await?;
        task.prints("three").await?;
        task.until("both wait", |list| behind(list) == 2).await?;
        let places = same_instant::hold_places(&task.f.pool).await?;
        {
            let mut thrown = Box::pin(task.throws_lines(i64::MAX));
            assert!(
                tokio::time::timeout(Duration::from_secs(2), &mut thrown)
                    .await
                    .is_err(),
                "it didn't wait for the lock"
            );
            assert!(
                task.rows_are_free().await?,
                "it holds the reports while it waits for the lock"
            );
            places.rollback().await?;
            assert_eq!(thrown.await?.0, 204);
        }
        assert_eq!(behind(&task.list().await?), 0, "both are gone");
        Ok(())
    })
    .await
}

// TEST: GW-I-754
/// The agent stops the watcher: its lines are withdrawn behind that lock, too. It held the newest while it asked for the older
/// ones, against whoever throws them away.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_754_a_stopped_watchers_lines_are_taken_behind_the_lock_of_the_places(
    pool: PgPool,
) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        task.prints("two").await?;
        task.prints("three").await?;
        task.until("both wait", |list| behind(list) == 2).await?;
        let places = same_instant::hold_places(&task.f.pool).await?;
        task.journal(json!({"type":"watcher.ended","watcher":"w1","reason":"stopped_by_agent"}))
            .await?;
        // Not for long: whoever stops the watcher waits as long as any look at the store may take.
        let waited =
            same_instant::until_this_waits(&task.f.pool, "SELECT pg_advisory_xact_lock%").await;
        assert!(
            waited.is_ok(),
            "taken without the lock, {} are left",
            behind(&task.list().await?)
        );
        let free = task.rows_are_free().await?;
        places.rollback().await?;
        assert!(free, "it holds the reports while it waits for the lock");
        task.until("they are withdrawn", |list| behind(list) == 0)
            .await?;
        Ok(())
    })
    .await
}

// TEST: GW-I-735
/// A run is refused; the person's next one is stopped while a report waits behind it. The refusal still stands, so that report
/// waits like the one that comes a moment later, and both go together.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_735_a_report_behind_a_stopped_run_waits_with_the_later_ones(
    pool: PgPool,
) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        send(task.f, &task.cookie, &task.id, "Look").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.prints("two").await?;
        task.stops().await?;
        task.prints("three").await?;
        if let Some((text, _)) = task.turn(LOOKS).await? {
            return Err(format!("went into the refusal: {text}").into());
        }
        task.until("both wait", |list| behind(list) == 2).await?;
        assert_eq!(task.sends_lines().await?.0, 204);
        let (text, _) = task.turn(support::liveness()).await?.ok_or("lost")?;
        let (two, three) = (text.find("two"), text.find("three"));
        assert!(two.is_some() && two < three, "{text}");
        Ok(())
    })
    .await
}

// TEST: GW-I-736
/// Two watchers print in turn behind a refused run. When their reports go they are one turn for each watcher, with each line
/// once and in its order, and a person's message has its place beside them.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_736_two_watchers_reports_go_as_one_turn_each(pool: PgPool) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        for number in 10..22 {
            let watcher = if number % 2 == 0 { "w1" } else { "w2" };
            task.one_prints(watcher, &format!("line {number}")).await?;
        }
        task.until("they wait", |list| behind(list) == 12).await?;
        assert_eq!(task.sends_lines().await?.0, 204);
        let mut turns = Vec::new();
        while let Some((text, _)) = task.turn(Duration::from_secs(2)).await? {
            turns.push(text);
            task.ends(false).await?;
        }
        assert_eq!(turns.len(), 2, "{turns:#?}");
        let all = turns.join("\n");
        for number in 10..22 {
            assert_eq!(all.matches(&format!("line {number}")).count(), 1, "{all}");
        }
        for text in &turns {
            let places: Vec<_> = (10..22)
                .filter_map(|n| text.find(&format!("line {n}")))
                .collect();
            assert_eq!(places.len(), 6, "one watcher's: {text}");
            assert!(places.is_sorted(), "{text}");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-737
/// The task's decision engine is gone. A message is refused then, and so is Send them now: queued, the reports would fail with
/// the next look at the line and never reach the agent.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_737_send_them_now_is_refused_where_a_message_would_be(pool: PgPool) -> TestResult {
    with_task(pool, async |mut task| {
        task.prints("one").await?;
        task.turn(support::liveness()).await?.ok_or("no turn")?;
        task.ends(true).await?;
        task.prints("two").await?;
        task.until("it waits", |list| behind(list) == 1).await?;
        let engine = async |profile: Option<Value>| -> TestResult {
            sqlx::query("UPDATE conversations SET profile=$2, profile_id=CASE WHEN $2 IS NULL THEN NULL ELSE gen_random_uuid() END, \
                 profile_version=CASE WHEN $2 IS NULL THEN NULL ELSE 1 END WHERE id=$1")
                .bind(Uuid::parse_str(task.id.as_str())?)
                .bind(profile)
                .execute(&task.f.pool)
                .await?;
            Ok(())
        };
        engine(Some(json!({"decision_engine": "gone"}))).await?;
        let (status, answer) = task.sends_lines().await?;
        assert_eq!(
            (status, &answer["error"]["code"]),
            (409, &json!("decision_engine_unavailable"))
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(behind(&task.list().await?), 1, "it still waits");
        engine(None).await?;
        assert_eq!(task.sends_lines().await?.0, 204);
        let (text, _) = task.turn(support::liveness()).await?.ok_or("lost")?;
        assert!(text.contains("two"), "{text}");
        Ok(())
    })
    .await
}
