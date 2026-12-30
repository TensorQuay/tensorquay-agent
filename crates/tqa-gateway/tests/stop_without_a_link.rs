//! GW-I-592: a person presses Stop while the task's sandbox can't hear it. Written into a link that went silent, it is noted
//! as delivered though nobody read it; pressed with no link at all, it waits. Either way the run must stop once its
//! runtime is linked again.
#[path = "support/fixture.rs"]
mod support;

use std::{sync::atomic::Ordering, time::Duration};

use serde_json::json;
use sqlx::PgPool;
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_sandbox::SandboxBackend as _;
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame};
use uuid::Uuid;

const SHORT_IO: Duration = Duration::from_secs(1);

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A task whose run goes on in its sandbox.
async fn running(f: &Fixture) -> Result<(String, ConversationId, Runtime)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&task).await?;
    runtime
        .send(&ServerFrame::Event {
            seq: 1.into(),
            run_id: None,
            step: None,
            ts: "2026-12-23T12:00:00Z".into(),
            event: Event::RunStarted {
                run_id: "run-1".parse()?,
            },
        })
        .await?;
    f.until_sequence(&task.id, 1).await?;
    Ok((cookie, task.id, runtime))
}

/// One press of Stop; the page sends the same key again for the same run until it is loaded anew.
async fn stop(f: &Fixture, cookie: &str, id: &ConversationId, key: Uuid) -> TestResult {
    let accepted = f
        .action(
            &format!("/api/v1/conversations/{id}/runs/run-1/cancel"),
            cookie,
            Some(&key.to_string()),
            &json!({}),
        )
        .await?;
    assert_eq!(accepted.status(), 202, "the page says that it stops");
    Ok(())
}

/// Whether the runtime is told to stop the run within `wait`; anything else is passed over.
async fn told(runtime: &mut Runtime, wait: Duration) -> Result<bool> {
    let end = tokio::time::Instant::now() + wait;
    loop {
        let left = end.saturating_duration_since(tokio::time::Instant::now());
        match runtime.try_action(left).await? {
            None => return Ok(false),
            Some(ClientFrame::RunCancel { .. }) => return Ok(true),
            Some(_) => {}
        }
    }
}

fn config() -> String {
    format!("[limits]\nio_timeout={}\n", SHORT_IO.as_secs())
}

/// The gateway notes the action on `route` as delivered: written into the link, whoever reads it.
async fn until_written(f: &Fixture, id: &ConversationId, route: &str) -> TestResult {
    tokio::time::timeout(support::liveness(), async {
        loop {
            let state: String = sqlx::query_scalar(
                "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND route LIKE $2",
            )
            .bind(Uuid::parse_str(id.as_str())?)
            .bind(route)
            .fetch_one(&f.pool)
            .await?;
            if state == "delivered" {
                return Ok::<(), Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?
}

/// Stop is pressed while the link is silent, and written into it. Answers that link (kept open, unread) and the key.
async fn unheard(f: &Fixture) -> Result<(String, ConversationId, Runtime, Uuid)> {
    let (cookie, id, silent) = running(f).await?;
    let key = Uuid::now_v7();
    stop(f, &cookie, &id, key).await?;
    until_written(f, &id, "%/cancel").await?;
    Ok((cookie, id, silent, key))
}

/// As [`unheard`]; then the runtime registers anew, its run still going. The new link stands first.
async fn stopped_into_silence(f: &Fixture) -> Result<(String, ConversationId, [Runtime; 2], Uuid)> {
    let (cookie, id, silent, key) = unheard(f).await?;
    let runtime = f.runtime_for(&id).await?;
    Ok((cookie, id, [runtime, silent], key))
}

// TEST: GW-I-592
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_stop_written_into_a_silent_link_still_stops_the_run(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (_, _, [mut runtime, _silent], _) = stopped_into_silence(f).await?;
        // Twice as long as a message needs to be taken back (3 x io_timeout).
        assert!(
            told(&mut runtime, SHORT_IO * 6).await?,
            "the Stop is lost: the run goes on"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-592
/// On the new link the Stop goes out at once: here a message would be taken back only after 30 s, and the runtime is told
/// within 10.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_the_stop_goes_out_as_soon_as_the_runtime_is_linked_anew(
    pool: PgPool,
) -> TestResult {
    let long = Duration::from_secs(10);
    let config = format!("[limits]\nio_timeout={}\n", long.as_secs());
    support::run_configured(pool, None, &config, async |f| {
        let (_, _, [mut runtime, _silent], _) = stopped_into_silence(f).await?;
        assert!(
            told(&mut runtime, long).await?,
            "the Stop waits as long as a message does"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-592
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_second_press_on_the_same_page_stops_the_run(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, [mut runtime, _silent], key) = stopped_into_silence(f).await?;
        stop(f, &cookie, &id, key).await?;
        assert!(
            told(&mut runtime, SHORT_IO * 6).await?,
            "answered 202 a second time, and the run goes on"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-592
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_press_on_the_page_loaded_anew_stops_the_run(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, [mut runtime, _silent], _) = stopped_into_silence(f).await?;
        stop(f, &cookie, &id, Uuid::now_v7()).await?;
        assert!(told(&mut runtime, SHORT_IO * 6).await?);
        Ok(())
    })
    .await
}

// TEST: GW-I-592
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_stop_pressed_without_a_link_stops_the_run_at_the_redial(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, runtime) = running(f).await?;
        drop(runtime);
        f.until_unlinked(&id).await?;
        stop(f, &cookie, &id, Uuid::now_v7()).await?;
        tokio::time::sleep(SHORT_IO).await;
        let mut runtime = f.runtime_for(&id).await?;
        assert!(told(&mut runtime, SHORT_IO * 6).await?);
        Ok(())
    })
    .await
}

/// The task's history: each event's type, by its place.
async fn history(f: &Fixture, id: &ConversationId) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT frame->'event'->>'type' FROM events WHERE conversation_id = $1 ORDER BY seq",
    )
    .bind(Uuid::parse_str(id.as_str())?)
    .fetch_all(&f.pool)
    .await?)
}

/// The sandbox goes with nobody having heard the Stop, and the run must have its end before another starts: a runtime goes
/// on with whatever run its history leaves open, as soon as it has registered. Answers the old link, which comes to
/// nothing.
async fn lost_with_its_stop(f: &Fixture, id: &ConversationId, silent: Runtime) -> Result<Runtime> {
    let lost = f.backend.list().await?.pop().ok_or("no sandbox")?;
    f.backend.lose(&lost).await?;
    tokio::time::timeout(support::liveness(), async {
        loop {
            // The sandboxes first: one made after this look has seen the history that is read next.
            let made = f.backend.creates.load(Ordering::SeqCst);
            let events = history(f, id).await?;
            if events.iter().any(|event| event == "run.cancelled") {
                return Ok::<(), Box<dyn std::error::Error>>(());
            }
            assert!(
                made < 2,
                "the next sandbox started while the stopped run was still open: {events:?}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| "neither the run's end nor another sandbox")??;
    Ok(silent)
}

/// The next sandbox's runtime, once there is one.
async fn replacement(f: &Fixture, id: &ConversationId) -> Result<Runtime> {
    tokio::time::timeout(support::liveness(), async {
        while f.backend.creates.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| "no other sandbox started")?;
    f.forget_runtime(id)?;
    Box::pin(f.runtime_of_sandbox(id)).await
}

/// The runtime's next action, within one bound: each ping starts `try_action`'s own wait anew.
async fn next_action(runtime: &mut Runtime) -> Result<Option<ClientFrame>> {
    let wait = support::liveness();
    tokio::time::timeout(wait, runtime.try_action(wait))
        .await
        .map_err(|_| "nothing came but pings")?
}

async fn says(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> TestResult {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&Uuid::now_v7().to_string()),
            &json!({"text": text, "attachments": []}),
        )
        .await?;
    assert_eq!(sent.status(), 202);
    Ok(())
}

// TEST: GW-I-592
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_replacement_never_finds_a_stopped_run_open(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (_, id, silent, _) = unheard(f).await?;
        let before = history(f, &id).await?;
        let mut silent = lost_with_its_stop(f, &id, silent).await?;
        // Stopped by its person, once, and nothing it had written is gone.
        let mut expected = before;
        expected.push("run.cancelled".into());
        assert_eq!(history(f, &id).await?, expected);
        // The old runtime's own end comes late, if it still gets through: it is no second one.
        let late = ServerFrame::Event {
            seq: u64::try_from(expected.len())?.into(),
            run_id: Some("run-1".parse()?),
            step: None,
            ts: "2026-12-23T12:05:00Z".into(),
            event: Event::RunCancelled {
                run_id: "run-1".parse()?,
                cause: None,
            },
        };
        // Its link may be closed by now, which is as good.
        let _ = silent.send(&late).await;
        tokio::time::sleep(SHORT_IO).await;
        assert_eq!(history(f, &id).await?, expected, "one end, once");
        Ok(())
    })
    .await
}

// TEST: GW-I-592
/// Send now is a Stop that keeps what waits (GW-I-406): its message is the next sandbox's first turn, and the only one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_what_send_now_kept_is_the_replacements_next_turn(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, silent) = running(f).await?;
        says(f, &cookie, &id, "Do this instead").await?;
        let accepted = f
            .action(
                &format!("/api/v1/conversations/{id}/runs/run-1/send-now"),
                &cookie,
                Some(&Uuid::now_v7().to_string()),
                &json!({}),
            )
            .await?;
        assert_eq!(accepted.status(), 202);
        until_written(f, &id, "%/send-now").await?;
        let _silent = lost_with_its_stop(f, &id, silent).await?;
        let mut next = replacement(f, &id).await?;
        let first = next_action(&mut next).await?;
        assert!(
            matches!(&first, Some(ClientFrame::UserMessage { text, .. }) if text == "Do this instead"),
            "{first:?}"
        );
        assert!(next.try_action(SHORT_IO).await?.is_none());
        Ok(())
    })
    .await
}

// TEST: GW-I-592
/// A watcher that ran in the lost sandbox: its task is told so in a turn of its own. The Stop was for the run, and drops
/// only what a person had waiting behind it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_the_lost_sandboxs_watcher_is_still_told_of(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, mut silent) = running(f).await?;
        silent
            .send(&ServerFrame::Event {
                seq: 2.into(),
                run_id: Some("run-1".parse()?),
                step: None,
                // Now, or it would be an earlier sandbox's.
                ts: time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)?,
                event: Event::WatcherStarted {
                    watcher: "w1".into(),
                    command: "tail -f chat.log".into(),
                },
            })
            .await?;
        f.until_sequence(&id, 2).await?;
        stop(f, &cookie, &id, Uuid::now_v7()).await?;
        until_written(f, &id, "%/cancel").await?;
        let _silent = lost_with_its_stop(f, &id, silent).await?;
        let mut next = replacement(f, &id).await?;
        let first = next_action(&mut next).await?;
        assert!(
            matches!(&first, Some(ClientFrame::UserMessage { text, .. })
                if text.starts_with("Your watcher w1 ended: its sandbox stopped unexpectedly")),
            "{first:?}"
        );
        Ok(())
    })
    .await
}

/// The task's waiting and dropped messages as its page lists them: text, state and reason.
async fn listed(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<[String; 3]>> {
    let body: serde_json::Value = f
        .get(
            &format!("/api/v1/conversations/{id}/messages/queued"),
            cookie,
        )
        .await?
        .json()
        .await?;
    let items = body["items"].as_array().ok_or("items")?;
    let word = |item: &serde_json::Value, key: &str| item[key].as_str().unwrap_or("").to_owned();
    Ok(items
        .iter()
        .filter(|item| item["state"] != "sent")
        .map(|item| {
            [
                word(item, "text"),
                word(item, "state"),
                word(item, "reason"),
            ]
        })
        .collect())
}

/// One message before the Stop and one after it, then a second press: the first press is what counts.
async fn around_a_stop(f: &Fixture, cookie: &str, id: &ConversationId) -> TestResult {
    says(f, cookie, id, "Before").await?;
    stop(f, cookie, id, Uuid::now_v7()).await?;
    says(f, cookie, id, "After").await?;
    stop(f, cookie, id, Uuid::now_v7()).await?;
    // The run hasn't ended yet: neither is said to be unsent.
    let waiting = listed(f, cookie, id).await?;
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    assert!(
        waiting.iter().all(|[_, state, _]| state != "dropped"),
        "{waiting:?}"
    );
    Ok(())
}

/// What came before the Stop was dropped and is said so; what came after it is the next turn, alone.
async fn only_the_later_one_goes_out(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    runtime: &mut Runtime,
) -> TestResult {
    let turn = tokio::time::timeout(support::liveness(), async {
        loop {
            match next_action(runtime).await? {
                Some(ClientFrame::RunCancel { .. }) => {}
                other => return Ok::<_, Box<dyn std::error::Error>>(other),
            }
        }
    })
    .await
    .map_err(|_| "what was written after the Stop never goes out")??;
    assert!(
        matches!(&turn, Some(ClientFrame::UserMessage { text, .. }) if text == "After"),
        "{turn:?}"
    );
    let dropped = ["Before", "dropped", "run_cancelled"].map(String::from);
    assert_eq!(listed(f, cookie, id).await?, [dropped]);
    Ok(())
}

// TEST: GW-I-592
/// The ordinary case: the runtime hears the Stop and ends its run a moment later.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_what_is_written_after_a_stop_is_the_next_turn(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, mut runtime) = running(f).await?;
        around_a_stop(f, &cookie, &id).await?;
        assert!(told(&mut runtime, support::liveness()).await?);
        runtime
            .send(&ServerFrame::Event {
                seq: 2.into(),
                run_id: Some("run-1".parse()?),
                step: None,
                ts: "2026-12-23T12:00:05Z".into(),
                event: Event::RunCancelled {
                    run_id: "run-1".parse()?,
                    cause: None,
                },
            })
            .await?;
        f.until_sequence(&id, 2).await?;
        only_the_later_one_goes_out(f, &cookie, &id, &mut runtime).await
    })
    .await
}

// TEST: GW-I-592
/// And where the end comes much later, written by the gateway for a sandbox that was lost.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_what_is_written_after_an_unheard_stop_is_the_replacements_next_turn(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, silent) = running(f).await?;
        around_a_stop(f, &cookie, &id).await?;
        until_written(f, &id, "%/cancel").await?;
        let _silent = lost_with_its_stop(f, &id, silent).await?;
        let mut next = replacement(f, &id).await?;
        only_the_later_one_goes_out(f, &cookie, &id, &mut next).await
    })
    .await
}

// TEST: GW-I-592
/// A Stop long fulfilled stays on record. A gateway that starts anew, and so knows no link yet, sends it for no later run.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_an_old_runs_stop_is_never_sent_for_a_new_run(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, &config(), async |f| {
        let (cookie, id, mut runtime) = running(f).await?;
        stop(f, &cookie, &id, Uuid::now_v7()).await?;
        assert!(told(&mut runtime, support::liveness()).await?);
        let (old, new) = ("run-1", "run-2");
        for (seq, event) in [
            Event::RunCancelled {
                run_id: old.parse()?,
                cause: None,
            },
            Event::RunStarted {
                run_id: new.parse()?,
            },
        ]
        .into_iter()
        .enumerate()
        {
            runtime
                .send(&ServerFrame::Event {
                    seq: (u64::try_from(seq)? + 2).into(),
                    run_id: None,
                    step: None,
                    ts: "2026-12-24T05:00:00Z".into(),
                    event,
                })
                .await?;
        }
        f.until_sequence(&id, 3).await?;
        drop(runtime);
        f.restart().await?;
        let mut runtime = f.runtime_for(&id).await?;
        assert!(
            !told(&mut runtime, SHORT_IO * 6).await?,
            "the new run is told to stop"
        );
        assert_eq!(
            history(f, &id).await?,
            ["run.started", "run.cancelled", "run.started"]
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-592
/// The run ended by itself before its sandbox was lost, its Stop unheard: it has its end, and gets no second one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_run_that_ended_by_itself_before_the_loss_gets_no_second_end(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (cookie, id, mut silent, _) = unheard(f).await?;
        silent
            .send(&ServerFrame::Event {
                seq: 2.into(),
                run_id: Some("run-1".parse()?),
                step: None,
                ts: "2026-12-24T05:00:00Z".into(),
                event: Event::RunCompleted {
                    run_id: "run-1".parse()?,
                },
            })
            .await?;
        f.until_sequence(&id, 2).await?;
        let lost = f.backend.list().await?.pop().ok_or("no sandbox")?;
        f.backend.lose(&lost).await?;
        let mut next = replacement(f, &id).await?;
        assert_eq!(history(f, &id).await?, ["run.started", "run.completed"]);
        says(f, &cookie, &id, "And now this").await?;
        let turn = next_action(&mut next).await?;
        assert!(
            matches!(&turn, Some(ClientFrame::UserMessage { text, .. }) if text == "And now this"),
            "{turn:?}"
        );
        assert_eq!(history(f, &id).await?, ["run.started", "run.completed"]);
        Ok(())
    })
    .await
}

/// A write of the Stop's way fails once, as on a full disk (SQLSTATE 53100): `on` names the table and when. A sequence
/// counts the tries, as it isn't rolled back with them.
async fn full_once(f: &Fixture, on: &'static str) -> TestResult {
    sqlx::raw_sql(
        "CREATE SEQUENCE gw_i_592_tries;
         CREATE FUNCTION gw_i_592_full() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
             IF nextval('gw_i_592_tries') = 1 THEN
                 RAISE EXCEPTION 'could not extend file gw-i-592-made-up' USING ERRCODE = 'disk_full';
             END IF;
             RETURN NEW; END $$;",
    )
    .execute(&f.pool)
    .await?;
    sqlx::raw_sql(on).execute(&f.pool).await?;
    Ok(())
}

/// How often the write was tried.
async fn tries(f: &Fixture) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM gw_i_592_tries",
    )
    .fetch_one(&f.pool)
    .await?)
}

// TEST: GW-I-592
/// The disk is full as the Stop is taken up again for the new link: it goes out all the same.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_stop_whose_repeat_fails_on_a_full_disk_still_stops_the_run(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (_, id, _silent, _) = unheard(f).await?;
        full_once(
            f,
            "CREATE TRIGGER gw_i_592_full BEFORE UPDATE ON idempotency FOR EACH ROW
                 WHEN (OLD.execution_status IN ('sending', 'delivered') AND NEW.execution_status = 'queued'
                       AND OLD.route LIKE '%/cancel')
                 EXECUTE FUNCTION gw_i_592_full();",
        )
        .await?;
        let mut runtime = f.runtime_for(&id).await?;
        assert!(
            told(&mut runtime, SHORT_IO * 9).await?,
            "the Stop is lost with its one failed write ({} tries): the run goes on",
            tries(f).await?
        );
        assert_eq!(tries(f).await?, 2, "one that failed, one that went");
        Ok(())
    })
    .await
}

// TEST: GW-I-592
/// The disk is full as a lost sandbox's stopped run gets its end: no sandbox starts before the end is written.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_592_a_stopped_runs_end_that_fails_on_a_full_disk_is_written_before_the_next_sandbox(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (_, id, silent, _) = unheard(f).await?;
        full_once(
            f,
            "CREATE TRIGGER gw_i_592_full BEFORE INSERT ON events FOR EACH ROW
                 WHEN (NEW.lifecycle = 'run.cancelled') EXECUTE FUNCTION gw_i_592_full();",
        )
        .await?;
        let _silent = lost_with_its_stop(f, &id, silent).await?;
        assert!(tries(f).await? >= 2, "the first write of the end failed");
        let ends = history(f, &id).await?;
        assert_eq!(
            ends.iter()
                .filter(|event| *event == "run.cancelled")
                .count(),
            1,
            "{ends:?}"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-637
/// A run its own person stopped has no cause, also when the gateway writes its end: it reads "Stopped." and nothing more.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_637_a_persons_own_stop_names_no_cause(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, &config(), async |f| {
        let (_, id, silent, _) = unheard(f).await?;
        let _silent = lost_with_its_stop(f, &id, silent).await?;
        let end: serde_json::Value = sqlx::query_scalar(
            "SELECT frame->'event' FROM events WHERE conversation_id = $1 AND lifecycle = 'run.cancelled'",
        )
        .bind(Uuid::parse_str(id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(end, json!({"type": "run.cancelled", "run_id": "run-1"}));
        Ok(())
    })
    .await
}
