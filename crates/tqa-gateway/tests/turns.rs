//! GW-I-661 to GW-I-666: the last turns of a task, whole, for a page that shows its newest part first.
#[path = "support/fixture.rs"]
mod support;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult};
use tqa_types::{ConversationId, ServerFrame};
use uuid::Uuid;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// Numbers by chance, the same for the same seed.
struct Chance(u64);
impl Chance {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % limit
    }
}

/// A journal as it is stored: each event's sequence is its place, counted from one.
#[derive(Default)]
struct Journal(Vec<Value>);
impl Journal {
    fn add(&mut self, run: Option<&str>, step: Option<u64>, event: &Value) {
        let seq = self.0.len() + 1;
        let ts = format!(
            "2026-12-27T{:02}:{:02}:{:02}Z",
            seq / 3600 % 24,
            seq / 60 % 60,
            seq % 60
        );
        self.0.push(json!({"type": "event", "seq": seq, "run_id": run, "step": step, "ts": ts, "event": event}));
    }
    fn says(&mut self, text: &str) {
        self.add(
            None,
            None,
            &json!({"type": "message.user", "text": text, "attachments": []}),
        );
    }
    fn begins(&mut self, run: &str) {
        self.add(
            Some(run),
            None,
            &json!({"type": "run.started", "run_id": run}),
        );
    }
    fn ends(&mut self, run: &str, how: u64) {
        let event = match how % 3 {
            0 => json!({"type": "run.completed", "run_id": run}),
            1 => json!({"type": "run.cancelled", "run_id": run}),
            _ => json!({"type": "run.failed", "run_id": run, "code": "io", "reason": "x"}),
        };
        self.add(Some(run), None, &event);
    }
    fn text(&mut self, run: &str, step: u64, kind: &str, text: &str) {
        self.add(Some(run), Some(step), &json!({"type": kind, "text": text}));
    }
    /// One piece of a step's thinking or text, or something that may come between two.
    fn piece(&mut self, name: &str, step: u64, piece: u64, chance: &mut Chance) {
        let kind = if chance.below(3) == 0 {
            "text.delta"
        } else {
            "reasoning.delta"
        };
        match chance.below(30) {
            // Written as JSON each of these takes six bytes; and a piece that is too large to be put together.
            0 => self.text(name, step, kind, &"\u{1}".repeat(4_000)),
            1 => self.text(name, step, kind, &"L".repeat(5_000)),
            // A zero byte is kept as a file.
            2 => self.text(name, step, kind, "a\u{0}b"),
            3 => self.add(Some(name), Some(step), &json!({"type": "step.started", "step": step, "attempt": 2})),
            4 => self.add(Some(name), Some(step), &json!({"type": "provider.retry", "attempt": 1, "delay_ms": 1, "reason": "http 503"})),
            5 => self.text("another", 1, kind, "of another run"),
            _ => self.text(name, step, kind, &format!("{piece} \u{e4}\u{1f600} ")),
        }
    }
    /// A run of `steps` steps: thinking and text in pieces, with everything between them that may come.
    fn run(&mut self, name: &str, steps: u64, chance: &mut Chance) {
        self.begins(name);
        for step in 1..=steps {
            self.add(
                Some(name),
                Some(step),
                &json!({"type": "step.started", "step": step, "attempt": 1}),
            );
            for piece in 0..chance.below(40) {
                self.piece(name, step, piece, chance);
            }
            self.add(
                Some(name),
                Some(step),
                &json!({"type": "step.completed", "step": step, "duration_ms": 1}),
            );
        }
    }
    /// Runs of all ends, some with something between them; the last may still go.
    fn by_chance(seed: u64, runs: u64) -> Self {
        let (mut journal, mut chance) = (Self::default(), Chance(seed));
        for number in 1..=runs {
            if chance.below(3) == 0 {
                journal.add(None, None, &json!({"type": "watcher.ended", "watcher": "w1", "reason": "exited", "status": "0"}));
            }
            journal.says(if chance.below(4) == 0 {
                "with \u{0} a zero"
            } else {
                "go on"
            });
            let name = format!("r-{number}");
            let steps = 1 + chance.below(4);
            journal.run(&name, steps, &mut chance);
            if number < runs || chance.below(2) == 0 {
                journal.ends(&name, chance.below(3));
            }
        }
        journal
    }
    async fn stored(&self, f: &Fixture, id: &ConversationId) -> TestResult {
        for frame in &self.0 {
            let frame = ServerFrame::parse(&serde_json::to_vec(frame)?)?;
            f.gateway.events().append(id, frame).await?;
        }
        Ok(())
    }
}

fn is(frame: &Value, kinds: &[&str]) -> bool {
    frame["event"]["type"]
        .as_str()
        .is_some_and(|kind| kinds.contains(&kind))
}
const ENDS: [&str; 3] = ["run.completed", "run.cancelled", "run.failed"];
const TEXTS: [&str; 2] = ["text.delta", "reasoning.delta"];

/// The page's rule, written down once more for itself: what `frames` are with neighbouring pieces put together.
fn together(frames: &[Value], newest: u64) -> Fallible<Vec<Value>> {
    let mut all: Vec<Value> = Vec::new();
    let mut held = 0;
    for frame in frames {
        let text = frame["event"]["text"].as_str().unwrap_or_default();
        let alone = !is(frame, &TEXTS)
            || text.len() > 4096
            || text.contains('\u{0}')
            || frame["seq"].as_u64() == Some(newest);
        let fits = (held + text.len()) / 32_768 == held / 32_768;
        if let Some(last) = all.last_mut()
            && !alone
            && last["open"] == json!(true)
            && ["run_id", "step"]
                .iter()
                .all(|field| last[field] == frame[field])
            && last["event"]["type"] == frame["event"]["type"]
        {
            held += text.len();
            if fits {
                let joined = last["event"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
                    + text;
                last["event"]["text"] = joined.into();
                last["seq"] = frame["seq"].clone();
                last["joined"] = (last["joined"].as_u64().unwrap_or(1) + 1).into();
                continue;
            }
        } else {
            held = text.len();
        }
        let mut one = frame.clone();
        one["open"] = (!alone).into();
        all.push(one);
    }
    // As the gateway writes a frame.
    all.into_iter()
        .map(|mut one| {
            let joined = one["joined"].clone();
            if let Some(fields) = one.as_object_mut() {
                fields.retain(|name, _| name != "open" && name != "joined");
            }
            let mut one = serde_json::to_value(ServerFrame::parse(&serde_json::to_vec(&one)?)?)?;
            if !joined.is_null() {
                one["joined"] = joined;
            }
            Ok(one)
        })
        .collect()
}

async fn turns(f: &Fixture, cookie: &str, id: &ConversationId, query: &str) -> Fallible<Value> {
    let answer = f
        .get(&format!("/api/v1/conversations/{id}/turns?{query}"), cookie)
        .await?;
    let status = answer.status();
    let body = answer.text().await?;
    assert_eq!(status, 200, "{query}: {body}");
    Ok(serde_json::from_str(&body)?)
}
fn list<'a>(value: &'a Value, field: &str) -> &'a [Value] {
    value[field].as_array().map_or(&[], Vec::as_slice)
}
fn number(value: &Value, field: &str) -> u64 {
    value[field].as_u64().unwrap_or(u64::MAX)
}
/// The task's owner, their cookie and a task with this journal.
async fn task(f: &Fixture, journal: &Journal) -> Fallible<(String, ConversationId)> {
    let (owner, cookie) = f.admin().await?;
    let conversation = f.conversation(owner.id).await?;
    journal.stored(f, &conversation.id).await?;
    Ok((cookie, conversation.id))
}
async fn leave_out(f: &Fixture, id: &ConversationId, parts: &Value) -> TestResult {
    sqlx::query("UPDATE conversations SET left_out = $2 WHERE id = $1")
        .bind(Uuid::parse_str(id.as_str())?)
        .bind(parts)
        .execute(&f.pool)
        .await?;
    Ok(())
}

// TEST: GW-I-661
// TEST: GW-I-662
/// Read back to the beginning in answers of any size, a task's turns are its whole journal: each once, each whole, each beginning
/// right behind the end of a run, with the run before it named. Neighbouring pieces of a text come as one, by the rule that
/// `together` says once more; no frame is too large for a page, and the newest event stands alone.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_661_the_turns_read_back_are_the_whole_journal(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        for seed in 1..=6 {
            let journal = Journal::by_chance(seed, 9);
            let id = f.conversation(owner.id).await?.id;
            journal.stored(f, &id).await?;
            let newest = journal.0.len() as u64;
            for (limit, bytes) in [
                (1, 4_194_304),
                (2, 4_194_304),
                (30, 60_000),
                (30, 4_194_304),
            ] {
                let what = format!("seed {seed}, {limit} turns, {bytes} bytes");
                let (mut before, mut read) = (newest + 1, Vec::new());
                loop {
                    let mut answer = turns(
                        f,
                        &cookie,
                        &id,
                        &format!("before={before}&limit={limit}&bytes={bytes}"),
                    )
                    .await?;
                    let from = number(&answer, "from");
                    assert_eq!(list(&answer, "segments").len(), 1, "{what}");
                    let segment = answer["segments"][0].clone();
                    assert_eq!(
                        (number(&segment, "from"), from < before),
                        (from, true),
                        "{what}"
                    );
                    let mut items = list(&segment, "items").to_vec();
                    while answer["goes_on"].is_object() {
                        let next = answer["goes_on"].clone();
                        let query = format!(
                            "after={}&through={}&bytes={bytes}",
                            next["after"], next["through"]
                        );
                        answer = turns(f, &cookie, &id, &query).await?;
                        items.extend(list(&answer["segments"][0], "items").iter().cloned());
                    }
                    let place = usize::try_from(from)? - 1;
                    let earlier = &journal.0[..place];
                    assert!(
                        place == 0 || is(&journal.0[place - 1], &ENDS),
                        "{what}: {from} is in a run"
                    );
                    let run = earlier.iter().rfind(|frame| is(frame, &ENDS));
                    assert_eq!(
                        segment["run"]["id"],
                        run.map_or(Value::Null, |run| run["run_id"].clone()),
                        "{what}"
                    );
                    items.append(&mut read);
                    read = items;
                    if from == 1 {
                        break;
                    }
                    before = from;
                }
                // Texts that came in several answers are divided elsewhere: put together once more they are the same.
                let texts = |frames: &[Value]| -> Vec<(Value, Value, Value, String)> {
                    let mut all: Vec<(Value, Value, Value, String)> = Vec::new();
                    for frame in frames {
                        let key = (
                            frame["run_id"].clone(),
                            frame["step"].clone(),
                            frame["event"]["type"].clone(),
                        );
                        let text = frame["event"]["text"].as_str().unwrap_or_default();
                        match all.last_mut() {
                            Some(last)
                                if is(frame, &TEXTS)
                                    && (&last.0, &last.1, &last.2) == (&key.0, &key.1, &key.2) =>
                            {
                                last.3.push_str(text);
                            }
                            _ => all.push((key.0, key.1, key.2, text.to_owned())),
                        }
                    }
                    all
                };
                assert_eq!(texts(&read), texts(&journal.0), "{what}");
                if bytes > 1_000_000 {
                    assert_eq!(read, together(&journal.0, newest)?, "{what}");
                    let single = read.iter().filter(|item| item["joined"].is_null()).count();
                    assert!(
                        single < read.len(),
                        "control: nothing was put together in seed {seed}"
                    );
                }
                let mut last = 0;
                for item in &read {
                    let joined = item["joined"].as_u64().unwrap_or(1);
                    assert_eq!(number(item, "seq"), last + joined, "{what}: a gap");
                    last = number(item, "seq");
                    assert_eq!(
                        item["ts"],
                        journal.0[usize::try_from(last - joined)?]["ts"],
                        "{what}: the first one's time"
                    );
                    assert!(
                        serde_json::to_vec(item)?.len() <= tqa_types::MAX_FRAME_BYTES,
                        "{what}"
                    );
                }
                assert_eq!(last, newest, "{what}");
                assert!(
                    read.last().is_some_and(|item| item["joined"].is_null()),
                    "{what}: the newest event"
                );
            }
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-663
/// One turn alone is more than an answer may hold: it comes in several, whole at the end, and never with another turn before it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_663_a_turn_that_is_too_much_for_one_answer_goes_on(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut journal = Journal::default();
        journal.says("first");
        journal.begins("r-1");
        journal.ends("r-1", 0);
        journal.says("second");
        journal.begins("r-2");
        for call in 0..40 {
            let call = format!("c-{call}");
            journal.add(Some("r-2"), Some(1), &json!({"type": "tool.call", "call_id": call, "name": "shell", "arguments": {}}));
            journal.add(Some("r-2"), Some(1), &json!({"type": "tool.result", "call_id": call, "status": "ok", "content": call.repeat(400)}));
        }
        let (cookie, id) = task(f, &journal).await?;
        let mut answer = turns(f, &cookie, &id, "bytes=5000").await?;
        assert_eq!((number(&answer, "from"), number(&answer, "earlier")), (4, 1));
        let (mut seqs, mut answers) = (Vec::new(), 1);
        loop {
            seqs.extend(list(&answer["segments"][0], "items").iter().map(|item| number(item, "seq")));
            assert_eq!(Some(&number(&answer["segments"][0], "through")), seqs.last(), "a segment says how far it goes");
            let next = answer["goes_on"].clone();
            if next.is_null() {
                break;
            }
            answer = turns(f, &cookie, &id, &format!("after={}&through={}&bytes=5000", next["after"], next["through"])).await?;
            answers += 1;
        }
        assert_eq!(seqs, (4..=journal.0.len() as u64).collect::<Vec<_>>());
        assert!(answers > 5, "control: {answers} answers");
        Ok(())
    })
    .await
}

// TEST: GW-I-663
/// Events kept as files count with what they take on the way out: the table's row of one says nothing of it. So does text that
/// the table presses together.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_663_files_and_pressed_text_count_with_their_real_size(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        for (what, letter) in [("files", "\u{0}"), ("pressed text", "a")] {
            let mut journal = Journal::default();
            journal.says("go on");
            journal.begins("r-1");
            for call in 0..20 {
                let call = format!("c-{call}");
                journal.add(Some("r-1"), Some(1), &json!({"type": "tool.call", "call_id": call, "name": "shell", "arguments": {}}));
                journal.add(Some("r-1"), Some(1), &json!({"type": "tool.result", "call_id": call, "status": "ok", "content": letter.repeat(6_000)}));
            }
            let id = f.conversation(owner.id).await?.id;
            journal.stored(f, &id).await?;
            let bytes = 50_000;
            let mut answer = turns(f, &cookie, &id, &format!("bytes={bytes}")).await?;
            let mut seqs = Vec::new();
            loop {
                let items = list(&answer["segments"][0], "items");
                let took = serde_json::to_vec(items)?.len();
                assert!(items.len() == 1 || took < bytes + bytes / 10, "{what}: {} events, {took} bytes", items.len());
                seqs.extend(items.iter().map(|item| number(item, "seq")));
                let next = answer["goes_on"].clone();
                if next.is_null() {
                    break;
                }
                answer = turns(f, &cookie, &id, &format!("after={}&through={}&bytes={bytes}", next["after"], next["through"])).await?;
            }
            assert_eq!(seqs, (1..=journal.0.len() as u64).collect::<Vec<_>>(), "{what}");
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-664
/// A left-out part isn't sent: it counts as one turn, with its number of messages, and what counts for the agent comes in its
/// stead. The messages before are those that are in.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_664_a_left_out_part_is_named_and_not_sent(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        // Ten turns of three events each: turn n is 3n-2 to 3n.
        let mut journal = Journal::default();
        for number in 1..=10 {
            let run = format!("r-{number}");
            journal.says(&format!("message {number}"));
            journal.begins(&run);
            journal.ends(&run, 0);
        }
        let (cookie, id) = task(f, &journal).await?;
        let shown = |answer: &Value| -> Vec<(u64, u64)> {
            list(answer, "segments")
                .iter()
                .map(|segment| (number(segment, "from"), number(segment, "through")))
                .collect()
        };
        let parts = |answer: &Value| -> Vec<(u64, u64)> {
            list(answer, "left_out")
                .iter()
                .map(|part| (number(part, "from"), number(part, "messages")))
                .collect()
        };
        // Turns 3 to 5, and 8 to 10 at the very end.
        leave_out(
            f,
            &id,
            &json!([{"from": 7, "through": 15}, {"from": 22, "through": 30}]),
        )
        .await?;
        for (query, from, segments, earlier) in [
            ("limit=30", 1, vec![(1, 6), (16, 21)], 0),
            // The part at the end and one turn; both turns between the parts; the part before them too.
            ("limit=2", 19, vec![(19, 21)], 3),
            ("limit=3", 16, vec![(16, 21)], 2),
            ("limit=4", 7, vec![(16, 21)], 2),
            ("limit=5", 4, vec![(4, 6), (16, 21)], 1),
            ("limit=1&before=7", 4, vec![(4, 6)], 1),
        ] {
            let answer = turns(f, &cookie, &id, query).await?;
            assert_eq!(
                (
                    number(&answer, "from"),
                    shown(&answer),
                    number(&answer, "earlier")
                ),
                (from, segments, earlier),
                "{query}"
            );
            assert_eq!(parts(&answer), [(7, 3), (22, 3)], "{query}");
        }
        // Behind a part, the run before is the journal's, though it is left out.
        let answer = turns(f, &cookie, &id, "limit=30").await?;
        assert_eq!(
            answer["segments"][1]["run"],
            json!({"id": "r-5", "status": "completed"})
        );
        // Everything is left out: nothing is sent, and the task begins there.
        leave_out(f, &id, &json!([{"from": 1, "through": 30}])).await?;
        let answer = turns(f, &cookie, &id, "limit=30").await?;
        assert_eq!(
            (
                shown(&answer),
                number(&answer, "from"),
                number(&answer, "earlier")
            ),
            (vec![], 1, 0)
        );
        assert_eq!(parts(&answer), [(1, 10)]);
        Ok(())
    })
    .await
}

/// How many events were read since the database began to count.
async fn rows_read(f: &Fixture) -> Fallible<i64> {
    // A connection that told its counts within the last second tells the next ones only once it was idle for ten: each is asked
    // to tell at once. Its answer comes after it told. A connection still in use is waited for.
    let mut held = Vec::new();
    for _ in 0..200 {
        while let Some(connection) = f.pool.try_acquire() {
            held.push(connection);
        }
        if held.len() == usize::try_from(f.pool.size())? {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        held.len(),
        usize::try_from(f.pool.size())?,
        "a connection stayed in use"
    );
    for connection in &mut held {
        sqlx::query("SELECT pg_stat_force_next_flush()")
            .execute(&mut **connection)
            .await?;
    }
    let first = held.first_mut().ok_or("no connection")?;
    Ok(sqlx::query_scalar("SELECT coalesce(idx_tup_fetch, 0) + seq_tup_read FROM pg_stat_user_tables WHERE relname = 'events'")
        .fetch_one(&mut **first)
        .await?)
}

// TEST: GW-I-665
/// The last turns cost the same however long the task is, but for its messages, which are counted; and a run of 40,000 pieces comes
/// as a few hundred events.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_665_the_last_turns_of_a_long_task_cost_little(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let id = f.conversation(owner.id).await?.id;
        let uuid = Uuid::parse_str(id.as_str())?;
        // 1,000 turns of a message, a run's start, 47 pieces of thinking and the run's end; then one of 40,000 pieces that still goes.
        sqlx::query(
            "INSERT INTO events (conversation_id, seq, run_id, step, ts, frame, lifecycle) \
             SELECT $1, n, run, CASE WHEN event->>'type' = 'reasoning.delta' THEN 1 END, now(), jsonb_build_object('type', 'event', 'seq', n, 'run_id', run, \
               'step', CASE WHEN event->>'type' = 'reasoning.delta' THEN 1 END, 'ts', '2026-12-27T00:00:00Z', 'event', event), \
               CASE WHEN event->>'type' IN ('run.started', 'run.completed') THEN event->>'type' END FROM ( \
             SELECT n, place, CASE WHEN place > 0 THEN 'r-' || turn END AS run, CASE \
               WHEN place = 0 THEN '{\"type\": \"message.user\", \"text\": \"go on\", \"attachments\": []}'::jsonb \
               WHEN place = 1 THEN jsonb_build_object('type', 'run.started', 'run_id', 'r-' || turn) \
               WHEN place = 49 AND turn < 1000 THEN jsonb_build_object('type', 'run.completed', 'run_id', 'r-' || turn) \
               ELSE '{\"type\": \"reasoning.delta\", \"text\": \"a few words \"}'::jsonb END AS event \
             FROM (SELECT n, least((n - 1) / 50, 1000) AS turn, n - 1 - 50 * least((n - 1) / 50, 1000) AS place FROM generate_series(1, 90000) n) placed) made",
        )
        .bind(uuid)
        .execute(&f.pool)
        .await?;
        sqlx::query("ANALYZE events").execute(&f.pool).await?;
        let answer = turns(f, &cookie, &id, "limit=1").await?;
        let items = list(&answer["segments"][0], "items");
        assert_eq!((number(&answer, "from"), number(&answer, "earlier")), (50_001, 1_000));
        assert_eq!(items.iter().map(|item| item["joined"].as_u64().unwrap_or(1)).sum::<u64>(), 40_000);
        assert!(items.len() < 100, "{} events", items.len());
        let before = rows_read(f).await?;
        let answer = turns(f, &cookie, &id, "before=50001&limit=30").await?;
        assert_eq!(number(&answer, "from"), 48_501);
        let read = rows_read(f).await? - before;
        // 1,500 events of its own, 1,000 messages, and the ends of runs; fewer would mean that the count came too early.
        assert!((1_500..4_000).contains(&read), "{read} rows for thirty turns of 90,000 events");
        Ok(())
    })
    .await
}

// TEST: GW-I-666
/// Only the task's owner reads them; a wrong question is refused, and a client gets no reasoning item here either.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_666_only_its_owner_reads_a_tasks_turns(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let mut journal = Journal::default();
        journal.says("think");
        journal.begins("r-1");
        journal.add(
            Some("r-1"),
            Some(1),
            &json!({"type": "reasoning.state", "bytes": 15, "model": "m", "protocol": "openai_responses", "route": "r", "item": r#"{"id":"sealed"}"#}),
        );
        journal.ends("r-1", 0);
        let (cookie, id) = task(f, &journal).await?;
        let answer = turns(f, &cookie, &id, "").await?;
        let state = answer["segments"][0]["items"][2]["event"].clone();
        assert_eq!((state["type"].as_str(), &state["item"]), (Some("reasoning.state"), &Value::Null));
        for query in ["limit=0", "limit=101", "bytes=0", "bytes=4194305", "after=1", "through=2", "after=2&through=2", "after=1&through=9",
            "after=1&through=3&before=2", "before=x", "last=1"]
        {
            let status = f.get(&format!("/api/v1/conversations/{id}/turns?{query}"), &cookie).await?.status();
            assert_eq!(status, 400, "{query}");
        }
        let (_, other) = f.member("another@example.invalid").await?;
        let path = format!("/api/v1/conversations/{id}/turns");
        assert_eq!(f.get(&path, &other).await?.status(), 403);
        assert_eq!(f.get(&path, "").await?.status(), 401);
        let unknown = format!("/api/v1/conversations/{}/turns", Uuid::now_v7());
        assert_eq!(f.get(&unknown, &cookie).await?.status(), 404);
        // A task that has nothing yet.
        let (owner, _) = f.admin_once().await?;
        let empty = f.conversation(owner.id).await?.id;
        let answer = turns(f, &cookie, &empty, "").await?;
        assert_eq!((list(&answer, "segments").len(), number(&answer, "earlier")), (0, 0));
        Ok(())
    })
    .await
}
