//! ADR-0039 slice 5: the task's screen notices, read by its owner.
//! - GW-I-225: `GET /api/v1/conversations/{id}/screen/notices` answers the newest 100 notices oldest first, each with
//!   its kind, who, when and the event it came after, and a hand-back's length and how it ended; another person's task
//!   is `403 forbidden`, a missing one `404`.
//! - GW-I-225: a Take over a restart cut short is handed back at the next start, before the gateway listens (`ended:
//!   restart`, no length), once; a Take over already handed back gets nothing more.
//! - GW-I-500: the hand-back notice names what ended the Take over, stored and live (ADR-0039 section 6, amended 19 Dec
//!   2026): Hand back, the page closed, the sandbox lost, its environment changed, the share withdrawn, the person
//!   disabled, a restart. A bridge that drops while the sandbox still runs is GW-I-502's (`screen_viewer.rs`).
#[path = "support/shared_files.rs"]
mod shared_files;
#[path = "support/fixture.rs"]
mod support;
#[path = "support/take_over.rs"]
mod take_over;

use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Fixture, TestResult, call};
use tqa_sandbox::SandboxBackend;
use uuid::Uuid;

/// A notice of `kind` stored for `conversation` by `user`, `minutes` past a fixed hour.
async fn stored(
    f: &Fixture,
    (conversation, user): (Uuid, Uuid),
    kind: &str,
    minutes: i64,
    after_seq: i64,
) -> TestResult {
    let hand_back = kind == "screen.handed_back";
    sqlx::query(
        "INSERT INTO screen_notices (id,conversation_id,kind,by_user,by_name,at,after_seq,seconds,ended) \
         VALUES ($1,$2,$3,$4,'owner@example.invalid',TIMESTAMPTZ '2026-10-05 12:00:00Z' + make_interval(mins => $5::int),$6,$7,$8)",
    )
    .bind(Uuid::now_v7())
    .bind(conversation)
    .bind(kind)
    .bind(user)
    .bind(i32::try_from(minutes)?)
    .bind(after_seq)
    .bind(hand_back.then_some(95_i64))
    .bind(hand_back.then_some("socket_closed"))
    .execute(&f.pool)
    .await?;
    Ok(())
}

async fn notices(
    f: &Fixture,
    id: &str,
    cookie: &str,
) -> Result<(u16, Value), Box<dyn std::error::Error>> {
    call(
        f,
        Method::GET,
        &format!("/api/v1/conversations/{id}/screen/notices"),
        cookie,
        (None, None),
    )
    .await
}

// TEST: GW-I-225
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_225_the_owner_reads_the_newest_notices_oldest_first(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let id = Uuid::parse_str(task.id.as_str())?;
        let (status, body) = notices(f, task.id.as_str(), &cookie).await?;
        assert_eq!((status, &body), (200, &json!({"items": []})));
        // Stored out of order: the answer is by time.
        stored(f, (id, owner.id), "screen.handed_back", 2, 7).await?;
        stored(f, (id, owner.id), "screen.taken_over", 1, 7).await?;
        stored(f, (id, owner.id), "screen.signed_out", 3, 9).await?;
        let (status, body) = notices(f, task.id.as_str(), &cookie).await?;
        assert_eq!(status, 200, "{body}");
        let by = json!({"id": owner.id.to_string(), "name": "owner@example.invalid"});
        assert_eq!(
            body,
            json!({"items": [
                {"kind": "screen.taken_over", "by": by, "at": "2026-10-05T12:01:00Z", "after_seq": 7},
                {"kind": "screen.handed_back", "by": by, "at": "2026-10-05T12:02:00Z", "after_seq": 7,
                    "seconds": 95, "ended": "socket_closed"},
                {"kind": "screen.signed_out", "by": by, "at": "2026-10-05T12:03:00Z", "after_seq": 9},
            ]})
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-225
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_225_only_the_newest_100_are_read(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let id = Uuid::parse_str(task.id.as_str())?;
        for minute in 0..101 {
            stored(f, (id, owner.id), "screen.signed_out", minute, minute).await?;
        }
        let (status, body) = notices(f, task.id.as_str(), &cookie).await?;
        assert_eq!(status, 200, "{body}");
        let items = body["items"].as_array().ok_or("items")?;
        assert_eq!(items.len(), 100);
        // The oldest is dropped; the rest are oldest first.
        assert_eq!(items[0]["after_seq"], 1);
        assert_eq!(items[99]["after_seq"], 100);
        Ok(())
    })
    .await
}

// TEST: GW-I-225
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_225_another_persons_task_is_forbidden_and_a_missing_one_not_found(
    pool: PgPool,
) -> TestResult {
    support::run(pool, async |f| {
        let (owner, _) = f.admin().await?;
        let (_, other_cookie) = f.member("other@example.invalid").await?;
        let task = f.conversation(owner.id).await?;
        let (status, body) = notices(f, task.id.as_str(), &other_cookie).await?;
        assert_eq!(
            (status, &body["error"]["code"]),
            (403, &json!("forbidden")),
            "{body}"
        );
        let (status, _) = notices(f, &Uuid::now_v7().to_string(), &other_cookie).await?;
        assert_eq!(status, 404);
        Ok(())
    })
    .await
}

/// The kind, how it ended and how long, of `conversation`'s newest notice.
async fn newest(
    f: &Fixture,
    conversation: Uuid,
) -> Result<(String, Option<String>, Option<i64>), sqlx::Error> {
    sqlx::query_as(
        "SELECT kind, ended, seconds FROM screen_notices WHERE conversation_id = $1 ORDER BY at DESC, id DESC LIMIT 1",
    )
    .bind(conversation)
    .fetch_one(&f.pool)
    .await
}

// TEST: GW-I-225
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_225_a_take_over_cut_short_by_a_restart_is_handed_back_at_start(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, "", async |f| {
        let (owner, _) = f.admin().await?;
        let held = Uuid::parse_str(f.conversation(owner.id).await?.id.as_str())?;
        let ended = Uuid::parse_str(f.conversation(owner.id).await?.id.as_str())?;
        sqlx::query(
            "INSERT INTO screen_notices (id,conversation_id,kind,by_user,by_name,at,after_seq) \
             VALUES ($1,$2,'screen.taken_over',$3,'owner@example.invalid',CURRENT_TIMESTAMP - interval '90 seconds',0)",
        )
        .bind(Uuid::now_v7())
        .bind(held)
        .bind(owner.id)
        .execute(&f.pool)
        .await?;
        stored(f, (ended, owner.id), "screen.taken_over", 1, 0).await?;
        stored(f, (ended, owner.id), "screen.handed_back", 2, 0).await?;
        // Recorded before the restarted gateway listens: there as soon as it answers.
        f.restart().await?;
        assert_eq!(
            newest(f, held).await?,
            ("screen.handed_back".to_owned(), Some("restart".to_owned()), None)
        );
        // Already handed back: nothing more; and another start adds nothing either.
        assert_eq!(newest(f, ended).await?.0, "screen.handed_back");
        f.restart().await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM screen_notices WHERE kind = 'screen.handed_back'")
            .fetch_one(&f.pool)
            .await?;
        assert_eq!(count, 2);
        Ok(())
    })
    .await
}

/// The live `screen.notice` of a hand-back on `stream`: how it ended and why.
async fn told(
    stream: &mut support::stream::Stream,
) -> std::result::Result<(String, Option<String>), Box<dyn std::error::Error>> {
    // The stream's own read gives up after 10 s (support's liveness); a notice may take longer (a loss the manager
    // notices first, or the 60 s bridge wait), so its timeouts are read past until 70 s have gone.
    let until = tokio::time::Instant::now() + Duration::from_secs(70);
    loop {
        let frame = match stream.next().await {
            Ok((_, frame)) => frame,
            Err(error)
                if error.is::<tokio::time::error::Elapsed>()
                    && tokio::time::Instant::now() < until =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        if matches!(
            frame,
            tqa_types::ServerFrame::ScreenNotice {
                kind: tqa_types::ScreenNoticeKind::HandedBack,
                ..
            }
        ) {
            let wire = serde_json::to_value(&frame)?;
            return Ok((
                wire["ended"].as_str().ok_or("ended")?.to_owned(),
                wire["why"].as_str().map(str::to_owned),
            ));
        }
    }
}

use std::time::Duration;
use take_over::{ended, take_over, until_hand_backs};

/// Long enough for a cause to be found once its sandbox has begun to end, well inside the 60 s bridge wait.
const FOUND: Duration = Duration::from_secs(20);

/// What every case checks: the stored hand-back is `expected` alone, and the page's stream was told the same.
async fn exactly(
    f: &Fixture,
    id: &tqa_types::ConversationId,
    stream: &mut support::stream::Stream,
    expected: (&str, Option<&str>),
) -> TestResult {
    let live = told(stream).await?;
    assert_eq!(
        (live.0.as_str(), live.1.as_deref()),
        expected,
        "the live screen.notice"
    );
    let stored = until_hand_backs(f, id, 1, FOUND).await?;
    // Nothing more comes after it: never also page_closed, socket_closed or bridge_lost.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        take_over::hand_backs(f, id).await?,
        stored,
        "one hand-back only"
    );
    assert_eq!(stored, [ended(expected.0, expected.1)]);
    let never: i64 =
        sqlx::query_scalar("SELECT count(*) FROM screen_notices WHERE ended = 'socket_closed'")
            .fetch_one(&f.pool)
            .await?;
    assert_eq!(never, 0, "socket_closed is never written");
    Ok(())
}

// TEST: GW-I-500
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_500_hand_back_and_a_closed_page_say_so(pool: PgPool) -> TestResult {
    use futures::SinkExt as _;
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        // Hand back.
        let task = f.conversation(owner.id).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        let mut held = take_over(f, &task.id, &cookie).await?;
        held.page
            .send(tokio_tungstenite::tungstenite::Message::Text(
                r#"{"type":"hand_back"}"#.into(),
            ))
            .await?;
        exactly(f, &task.id, &mut stream, ("hand_back", None)).await?;
        // The page closes (a closed tab, a reload, a lost connection): its socket ends from the page's side, the
        // sandbox stays. A message sent meanwhile still starts once it has.
        let task = f.conversation(owner.id).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        let mut held = take_over(f, &task.id, &cookie).await?;
        let accepted = f
            .action(
                &format!("/api/v1/conversations/{}/messages", task.id),
                &cookie,
                Some("held"),
                &json!({"text": "carry on"}),
            )
            .await?;
        assert_eq!(accepted.status(), 202);
        drop(held.page);
        exactly(f, &task.id, &mut stream, ("page_closed", None)).await?;
        match held.runtime.action().await? {
            tqa_types::ClientFrame::UserMessage { text, .. } => assert_eq!(text, "carry on"),
            other => return Err(format!("expected the held turn, got {other:?}").into()),
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-500
// The sandbox ends under the screen: lost (the fake engine's crash), or replaced for another environment. The manager
// notes the cause when the teardown begins, before it destroys anything, so a bridge that closes at once (here, as
// soon as the change is asked) still finds it.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_500_a_sandbox_that_ends_under_the_screen_says_why(pool: PgPool) -> TestResult {
    // The environment the second task changes to, checked and there before the gateway starts: it offers what its
    // settings hold at the start.
    sqlx::query("INSERT INTO templates (name,display_name,image,capabilities,is_default,version,last_set_by,check_state,checked_version) VALUES ('extra','Extra',$1,'{shell,browser,desktop}',false,1,'admin','verified',1) ON CONFLICT (name) DO NOTHING")
        .bind(format!("example/extra@sha256:{}", "5".repeat(64)))
        .execute(&pool)
        .await?;
    support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        // Lost: the engine's sandbox is gone and its runtime's link with it.
        let task = f.conversation(owner.id).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        let held = take_over(f, &task.id, &cookie).await?;
        let lost = f.backend.list().await?.pop().ok_or("the sandbox")?;
        f.backend.lose(&lost).await?;
        drop(held.runtime);
        drop(held.bridge);
        exactly(f, &task.id, &mut stream, ("sandbox_ended", Some("lost"))).await?;
        drop(held.page);

        // Its environment changed: the sandbox is replaced.
        let task = f.conversation(owner.id).await?;
        let mut stream = f.stream(&task.id, &cookie, 0).await?;
        let held = take_over(f, &task.id, &cookie).await?;
        let (status, answer) = support::call(
            f,
            Method::PUT,
            &format!("/api/v1/conversations/{}/environment", task.id),
            &cookie,
            (Some(json!({"template": "extra"})), Some("switch")),
        )
        .await?;
        assert_eq!(status, 200, "{answer}");
        drop(held.bridge);
        exactly(
            f,
            &task.id,
            &mut stream,
            ("sandbox_ended", Some("environment_changed")),
        )
        .await?;
        drop(held.page);
        Ok(())
    })
    .await
}

// TEST: GW-I-500
// The person's right to the task ends, which ends its sandbox: told as access_changed, not as the sandbox's end.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_500_access_that_changed_says_so(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        // Access to the workspace ends for the one holding the screen, by the workspace owner's change.
        let w = shared_files::world(f).await?;
        let mut stream = f.stream(&w.lees, &w.lee.cookie, 0).await?;
        let held = take_over(f, &w.lees, &w.lee.cookie).await?;
        w.take_back(f, shared_files::Change::Removed).await?;
        drop(held.bridge);
        exactly(f, &w.lees, &mut stream, ("access_changed", None)).await?;
        drop(held.page);

        // An account turned off in Settings, by the administrator the shared world set up.
        let (_, admin) = f.login("admin@example.invalid").await?;
        let (person, cookie) = f.member("person@example.invalid").await?;
        let task = f.conversation(person.id).await?;
        let stream = f.stream(&task.id, &cookie, 0).await?;
        let held = take_over(f, &task.id, &cookie).await?;
        let (status, answer) = support::call(
            f,
            Method::PATCH,
            &format!("/api/v1/users/{}", person.id),
            &admin,
            (Some(json!({"disabled": true})), None),
        )
        .await?;
        assert_eq!(status, 200, "{answer}");
        drop(held.bridge);
        // Switched off, the person's stream ends too: the stored row is what says it.
        drop(stream);
        let stored = until_hand_backs(f, &task.id, 1, FOUND).await?;
        assert_eq!(stored, [ended("access_changed", None)]);
        drop(held.page);
        Ok(())
    })
    .await
}

// TEST: GW-I-500
// A restart while the screen is held: one hand-back, `restart`, with no length; the old process's closing sockets
// record nothing of their own.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_500_a_restart_says_restart_once(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, "", async |f| {
        let (owner, cookie) = f.admin().await?;
        let task = f.conversation(owner.id).await?;
        let held = take_over(f, &task.id, &cookie).await?;
        f.restart().await?;
        drop(held);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            take_over::hand_backs(f, &task.id).await?,
            [ended("restart", None)]
        );
        Ok(())
    })
    .await
}
