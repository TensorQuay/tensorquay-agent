//! GW-I-645 to GW-I-647, GW-I-653: what stands before a long task's last summary is kept beside the task, so that its runtime
//! loads the task from there on; and the pages of its history by their size.
#[path = "support/fixture.rs"]
mod support;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult};
use tqa_types::{ConversationId, Event, HISTORY_HEAD_FORM, Seq, ServerFrame};
use uuid::Uuid;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// `count` more runs behind `frames`, each of six steps, summed up before its fifth; `text` is each one's message.
fn runs(frames: &mut Vec<ServerFrame>, count: usize, text: &str) -> TestResult {
    let add = |frames: &mut Vec<ServerFrame>,
               run: Option<&str>,
               step: Option<u32>,
               event: Value|
     -> TestResult {
        let frame = json!({"type": "event", "seq": frames.len() + 1, "run_id": run, "step": step, "ts": "2026-12-27T00:00:00Z", "event": event});
        frames.push(ServerFrame::parse(&serde_json::to_vec(&frame)?)?);
        Ok(())
    };
    for _ in 0..count {
        let run = format!("r-{}", frames.len() + 1);
        add(
            frames,
            None,
            None,
            json!({"type": "message.user", "text": text, "attachments": []}),
        )?;
        add(
            frames,
            Some(&run),
            None,
            json!({"type": "run.started", "run_id": run}),
        )?;
        for step in 1..=6_u32 {
            if step == 5
                && let Some(plan) = tqa_context::plan_compaction_keeping(frames, 2)?
            {
                let summary = json!({"type": "compaction", "through_seq": plan.through_seq, "source": "fallback", "version": 1, "summary": plan.fallback});
                add(frames, Some(&run), Some(4), summary)?;
            }
            let call = format!("{run}-{step}");
            for event in [
                json!({"type": "step.started", "step": step, "attempt": 1}),
                json!({"type": "tool.call", "call_id": call, "name": "read_file", "arguments": {"path": format!("{call}.md")}}),
                json!({"type": "model.completed", "step": step, "attempt": 1, "finish_reason": "tool_calls"}),
                json!({"type": "tool.result", "call_id": call, "status": "ok", "content": format!("{call} says \u{0} {}", "x".repeat(300))}),
                json!({"type": "step.completed", "step": step, "duration_ms": 0}),
            ] {
                add(frames, Some(&run), Some(step), event)?;
            }
        }
        add(
            frames,
            Some(&run),
            None,
            json!({"type": "run.completed", "run_id": run}),
        )?;
    }
    Ok(())
}
/// Leaves out what `parts` say, as the runtime journals it.
fn choose(frames: &mut Vec<ServerFrame>, parts: &Value) -> TestResult {
    let frame = json!({"type": "event", "seq": frames.len() + 1, "run_id": null, "step": null, "ts": "2026-12-27T00:00:00Z",
        "event": {"type": "history.left_out", "parts": parts}});
    frames.push(ServerFrame::parse(&serde_json::to_vec(&frame)?)?);
    Ok(())
}
async fn store(f: &Fixture, id: &ConversationId, frames: &[ServerFrame]) -> TestResult {
    for frame in frames {
        f.gateway.events().append(id, frame.clone()).await?;
    }
    Ok(())
}

/// A task and its runtime's token.
async fn task(f: &Fixture, owner: Uuid, name: &str) -> Fallible<(ConversationId, String)> {
    let conversation = f.conversation(owner).await?;
    let tokens = f.gateway.runtime_tokens();
    let address = std::net::Ipv4Addr::LOCALHOST.into();
    let token = tokens
        .mint(&conversation.id, &name.parse()?, address)
        .await?;
    Ok((conversation.id, token.expose_secret().to_owned()))
}
async fn asked(f: &Fixture, token: &str, query: &str) -> Fallible<Value> {
    let request = f
        .client
        .get(f.url(&format!("/runtime/history?{query}")))
        .bearer_auth(token);
    let response = request.send().await?;
    assert_eq!(response.status(), 200, "{query}");
    Ok(response.json().await?)
}
/// What a runtime would leave out itself: the head of the whole.
fn wanted(frames: &[ServerFrame]) -> Fallible<Value> {
    let cut = tqa_context::from_summary(frames).ok_or("it wasn't cut")?;
    match cut.first() {
        Some(ServerFrame::Event {
            event: Event::HistoryHead(head),
            ..
        }) => Ok(serde_json::to_value(head)?),
        _ => Err("no head".into()),
    }
}
fn seqs(page: &Value) -> Vec<u64> {
    let items = page["items"].as_array().into_iter().flatten();
    items.filter_map(|item| item["seq"].as_u64()).collect()
}

// TEST: GW-I-645
/// The head is the one that a runtime makes of the whole journal, also as the task goes on and when its person goes back; events
/// that are kept as files are read for it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_645_the_head_is_what_a_runtime_makes_of_the_whole(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let (id, token) = task(f, owner.id, "heads").await?;
        f.gateway.task_heads_by_hand();
        let mut frames = Vec::new();
        let mut stored = 0;
        for round in 0..4 {
            runs(
                &mut frames,
                3,
                if round == 0 {
                    "begin \u{0} here"
                } else {
                    "go on"
                },
            )?;
            if round == 2 {
                let from = frames.len() - 60;
                let message = |frame: &ServerFrame| {
                    matches!(
                        frame,
                        ServerFrame::Event {
                            event: Event::MessageUser { .. },
                            ..
                        }
                    )
                };
                let at = frames
                    .iter()
                    .skip(from)
                    .position(message)
                    .ok_or("no message")?
                    + from
                    + 1;
                let parts = json!([{"from": at, "through": frames.len()}]);
                choose(&mut frames, &parts)?;
            }
            store(f, &id, &frames[stored..]).await?;
            stored = frames.len();
            f.gateway.task_heads_now().await?;
            let page = asked(f, &token, "from=summary&limit=1000&bytes=1048576").await?;
            let head = wanted(&frames)?;
            assert_eq!(page["head"], head, "round {round}");
            assert_eq!(page["form"], HISTORY_HEAD_FORM);
            assert_eq!(
                seqs(&page).first(),
                head["begin"].as_u64().as_ref(),
                "round {round}"
            );
            assert_eq!(
                seqs(&page).last(),
                Some(&(frames.len() as u64)),
                "round {round}"
            );
            let choices = page["choices"].as_array().ok_or("no choices")?;
            assert_eq!(choices.len(), usize::from(round >= 2), "round {round}");
        }

        // More than the worker reads at once: what it lets go of on the way hangs on the choices it knows from the start.
        runs(&mut frames, 14, "go on")?;
        // Back to the fourth message, far before the last head, and nothing else: the head before doesn't fit any more, so
        // this one is made from the first event, with every choice known.
        let fourth = frames
            .iter()
            .filter_map(|frame| match frame {
                ServerFrame::Event {
                    seq,
                    event: Event::MessageUser { .. },
                    ..
                } => Some(*seq),
                _ => None,
            })
            .nth(3)
            .ok_or("no fourth message")?;
        let far = json!([{"from": fourth, "through": frames.len()}]);
        choose(&mut frames, &far)?;
        store(f, &id, &frames[stored..]).await?;
        f.gateway.task_heads_now().await?;
        let page = asked(f, &token, "from=summary&limit=1000&bytes=1048576").await?;
        assert_eq!(page["head"], wanted(&frames)?, "gone back far");
        assert_eq!(page["choices"].as_array().map(Vec::len), Some(2));
        Ok(())
    })
    .await
}

// TEST: GW-I-646
/// Without a head the answer is right now, from the first event; a late one never takes a newer one's place; one of another form is
/// none; and a deleted task leaves none.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_646_a_missing_or_late_head_only_costs_time(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (id, token) = task(f, owner.id, "late-heads").await?;
        let uuid = Uuid::parse_str(id.as_str())?;
        let first = "from=summary&limit=1000&bytes=1048576";
        let mut frames = Vec::new();
        runs(&mut frames, 3, "go on")?;
        // The gateway makes one by itself, after the events.
        let (worked, its_token) = task(f, owner.id, "worked").await?;
        store(f, &worked, &frames).await?;
        let deadline = tokio::time::Instant::now() + support::liveness();
        while asked(f, &its_token, first).await?.get("head").is_none() {
            assert!(tokio::time::Instant::now() < deadline, "no head was made");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        f.gateway.task_heads_by_hand();
        store(f, &id, &frames).await?;
        let page = asked(f, &token, first).await?;
        assert!(page.get("head").is_none(), "{page}");
        assert_eq!(seqs(&page)[0], 1);
        f.gateway.task_heads_now().await?;
        let early = asked(f, &token, first).await?;
        // As of here the head is late, and the page still goes to the end.
        let since = frames.len();
        runs(&mut frames, 3, "go on")?;
        store(f, &id, &frames[since..]).await?;
        let page = asked(f, &token, first).await?;
        assert_eq!(page["head"], early["head"]);
        assert_eq!(seqs(&page).last(), Some(&(frames.len() as u64)));

        // Another gateway's worker has read further meanwhile.
        sqlx::query("UPDATE task_heads SET through = 1000000 WHERE conversation_id = $1")
            .bind(uuid)
            .execute(&f.pool)
            .await?;
        f.gateway.task_heads_now().await?;
        assert_eq!(
            asked(f, &token, first).await?["head"],
            early["head"],
            "it went back"
        );
        sqlx::query("UPDATE task_heads SET form = form + 1 WHERE conversation_id = $1")
            .bind(uuid)
            .execute(&f.pool)
            .await?;
        let page = asked(f, &token, first).await?;
        assert!(page.get("head").is_none(), "another form was given out");
        assert_eq!(seqs(&page)[0], 1);

        let gone = f
            .client
            .delete(f.url(&format!("/api/v1/conversations/{id}")))
            .header("cookie", &cookie);
        let gone = gone.header("origin", f.url("")).send().await?;
        assert!(gone.status().is_success(), "{}", gone.status());
        while f.gateway.purge_now().await?.more {}
        for table in ["task_heads", "left_out_choices"] {
            let left = format!("SELECT count(*) FROM {table} WHERE conversation_id = $1");
            let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(left))
                .bind(uuid)
                .fetch_one(&f.pool)
                .await?;
            assert_eq!(left, 0, "{table}");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-647
/// A head goes to the task's own runtime alone: the page's history has none, and a wrong question is refused.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_647_a_head_goes_to_its_own_runtime_alone(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let (id, token) = task(f, owner.id, "own-head").await?;
        let (_, other) = task(f, owner.id, "other-head").await?;
        f.gateway.task_heads_by_hand();
        let mut frames = Vec::new();
        runs(&mut frames, 3, "go on")?;
        store(f, &id, &frames).await?;
        f.gateway.task_heads_now().await?;
        assert!(
            asked(f, &token, "from=summary")
                .await?
                .get("head")
                .is_some(),
            "control"
        );
        let page = asked(f, &other, "from=summary").await?;
        assert!(
            page.get("head").is_none() && seqs(&page).is_empty(),
            "{page}"
        );
        let events = format!("/api/v1/conversations/{id}/events?after=0&limit=1000");
        let shown = f.get(&events, &cookie).await?.text().await?;
        assert!(shown.contains("go on") && !shown.contains("summarised_before"));
        assert_eq!(
            f.get("/runtime/history?from=summary", &cookie)
                .await?
                .status(),
            401
        );
        for query in [
            "from=middle",
            "from=summary&after=3",
            "bytes=0",
            "bytes=99999999",
            "from=start&conversation_id=x",
        ] {
            let request = f.client.get(f.url(&format!("/runtime/history?{query}")));
            assert_eq!(
                request.bearer_auth(&token).send().await?.status(),
                400,
                "{query}"
            );
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-653
/// Pages by their size give each event once and in order, at any size, also those kept as files; one event at least, however
/// large it is.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_653_pages_by_size_give_each_event_once(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let (id, token) = task(f, owner.id, "sized").await?;
        let mut frames = Vec::new();
        runs(&mut frames, 2, "go on")?;
        store(f, &id, &frames).await?;
        for bytes in [1_usize, 700, 5000, 1_048_576] {
            let (mut after, mut read, mut pages) = (0_u64, Vec::new(), 0);
            loop {
                let query = format!("after={after}&limit=1000&bytes={bytes}");
                let page = asked(f, &token, &query).await?;
                let items = page["items"].as_array().ok_or("no items")?;
                if items.is_empty() {
                    break;
                }
                let size: usize = items.iter().map(|item| item.to_string().len()).sum();
                assert!(items.len() == 1 || size <= bytes, "{size} of {bytes}");
                after = page["next_after"].as_u64().ok_or("no place")?;
                read.extend(items.clone());
                pages += 1;
            }
            assert_eq!(json!(read), serde_json::to_value(&frames)?, "{bytes}");
            assert_eq!(pages == frames.len(), bytes == 1, "{bytes}: {pages} pages");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-657
/// A runtime's word that its run still loads goes to the open pages and is not stored; the link goes on.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_657_a_run_that_loads_is_told_to_the_open_pages_and_not_stored(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = &conversation.id;
        let mut runtime = f.runtime(&conversation).await?;
        let mut open = f.stream(id, &cookie, 0).await?;
        let event = |seq: u64, event: Value| {
            let frame = json!({"type": "event", "seq": seq, "run_id": "r-1", "step": null, "ts": "2026-12-27T00:00:00Z", "event": event});
            ServerFrame::parse(&serde_json::to_vec(&frame).unwrap_or_default())
        };
        let loading = ServerFrame::RunLoading { run_id: "r-1".parse()? };
        runtime
            .send(&event(1, json!({"type": "run.started", "run_id": "r-1"}))?)
            .await?;
        runtime.send(&loading).await?;
        runtime.send(&loading).await?;
        runtime
            .send(&event(2, json!({"type": "run.cancelled", "run_id": "r-1"}))?)
            .await?;
        let mut told = Vec::new();
        loop {
            let (seq, frame) = open.next().await?;
            match (seq, &frame) {
                (None, ServerFrame::RunLoading { .. }) => told.push(frame),
                (Some(seq), _) if seq == Seq::from(2) => break,
                _ => {}
            }
        }
        assert_eq!(told, [loading.clone(), loading]);
        let stored: Vec<i64> =
            sqlx::query_scalar("SELECT seq FROM events WHERE conversation_id = $1 ORDER BY seq")
                .bind(Uuid::parse_str(id.as_str())?)
                .fetch_all(&f.pool)
                .await?;
        assert_eq!(stored, [1, 2]);
        Ok(())
    })
    .await
}

/// 5,000 short runs, each a start and an end.
async fn many_runs(f: &Fixture, task: Uuid) -> TestResult {
    sqlx::query(
        "INSERT INTO events (conversation_id, seq, run_id, ts, frame, lifecycle) \
         SELECT $1, n, 'r-' || (n + 1) / 2, now(), jsonb_build_object('type', 'event', 'seq', n, 'run_id', 'r-' || (n + 1) / 2, \
           'step', null, 'ts', '2026-12-27T00:00:00Z', 'event', jsonb_build_object('type', kind, 'run_id', 'r-' || (n + 1) / 2)), kind \
         FROM (SELECT n, CASE WHEN n % 2 = 1 THEN 'run.started' ELSE 'run.completed' END AS kind FROM generate_series(1, 10000) n) all_of_them",
    )
    .bind(task)
    .execute(&f.pool)
    .await?;
    sqlx::query("ANALYZE events").execute(&f.pool).await?;
    Ok(())
}
/// How many events were read since the database began to count.
async fn rows_read(f: &Fixture) -> Fallible<i64> {
    // What each connection has counted is told once it is idle for a moment.
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    Ok(sqlx::query_scalar(
        "SELECT coalesce(idx_tup_fetch, 0) + seq_tup_read FROM pg_stat_user_tables WHERE relname = 'events'",
    )
    .fetch_one(&f.pool)
    .await?)
}

// TEST: GW-I-658
/// Whether a run is the task's own is asked at each model call: however many runs the task has, the answer reads a few rows,
/// also for a run whose start isn't stored.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_658_whose_run_it_is_costs_the_same_in_a_task_of_many(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let (id, _) = task(f, owner.id, "many-runs").await?;
        let uuid = Uuid::parse_str(id.as_str())?;
        many_runs(f, uuid).await?;
        let before = rows_read(f).await?;
        for (run, own) in [
            ("r-1", true),
            ("r-2500", true),
            ("r-5000", true),
            ("r-5001", false),
        ] {
            assert_eq!(f.gateway.task_has_run(uuid, run).await?, own, "{run}");
        }
        let after = rows_read(f).await?;
        assert!(
            after - before < 100,
            "{} rows for four answers",
            after - before
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-659
/// A message, its run and its end cost no more in a task of many events than in a new one: nothing goes through them all.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_659_a_message_to_a_task_of_many_events_reads_few_of_them(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let conversation = f.conversation(owner.id).await?;
        let id = &conversation.id;
        many_runs(f, Uuid::parse_str(id.as_str())?).await?;
        let mut runtime = f.runtime(&conversation).await?;
        // The task's worker reads its journal beside this, page by page, from the first event on.
        let mut before = rows_read(f).await?;
        loop {
            let now = rows_read(f).await?;
            if now - before < 100 {
                break;
            }
            before = now;
        }
        let before = rows_read(f).await?;
        let path = format!("/api/v1/conversations/{id}/messages");
        let sent = f
            .action(
                &path,
                &cookie,
                Some("one-more"),
                &json!({"text": "one more"}),
            )
            .await?;
        assert_eq!(sent.status(), 202);
        runtime.answered(f, id).await?;
        let after = rows_read(f).await?;
        assert!(
            after - before < 500,
            "{} rows for one message",
            after - before
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-741
/// The person leaves out every summary there was: the kept head fits nothing any more and goes, or each start would load the
/// task twice (found by a review on 29 Dec 2026). The next summary makes one again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_741_a_head_that_fits_no_choice_goes(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let (id, token) = task(f, owner.id, "unfit").await?;
        f.gateway.task_heads_by_hand();
        let mut frames = Vec::new();
        runs(&mut frames, 3, "go on")?;
        store(f, &id, &frames).await?;
        f.gateway.task_heads_now().await?;
        let page = asked(f, &token, "from=summary&limit=1").await?;
        assert_eq!(page["head"], wanted(&frames)?, "control");

        let stored = frames.len();
        choose(&mut frames, &json!([{"from": 1, "through": stored}]))?;
        assert!(wanted(&frames).is_err(), "control: no summary stands");
        store(f, &id, &frames[stored..]).await?;
        f.gateway.task_heads_now().await?;
        let page = asked(f, &token, "from=summary&limit=1").await?;
        assert_eq!(page["head"], Value::Null, "it is still given");
        assert_eq!(seqs(&page), [1]);

        let stored = frames.len();
        runs(&mut frames, 3, "go on")?;
        store(f, &id, &frames[stored..]).await?;
        f.gateway.task_heads_now().await?;
        let page = asked(f, &token, "from=summary&limit=1").await?;
        assert_eq!(page["head"], wanted(&frames)?, "made again");
        Ok(())
    })
    .await
}
