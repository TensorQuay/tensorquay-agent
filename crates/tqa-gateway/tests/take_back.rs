//! GW-I-595: a person can take a message back until it is handed to the agent, also while the task's sandbox runs and its
//! runtime isn't linked. Until 18.7.0 that was refused as "already sent" though nobody had the message, and the agent did
//! what its person had wanted to take back once the link was there again.
#[path = "support/fixture.rs"]
mod support;

use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId, ServerFrame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Long enough for the gateway to have handed over a turn it was going to hand over.
const QUIET: Duration = Duration::from_secs(1);

/// A message's own key: its text, as a header can carry it.
fn key(text: &str) -> String {
    text.replace(' ', "-")
}

/// The message's id on the list of what waits.
async fn send(f: &Fixture, cookie: &str, id: &ConversationId, text: &str) -> Result<String> {
    let sent = f
        .action(
            &format!("/api/v1/conversations/{id}/messages"),
            cookie,
            Some(&key(text)),
            &json!({"text": text}),
        )
        .await?;
    assert_eq!(sent.status(), 202, "{text}");
    let body: Value = sent.json().await?;
    Ok(body["message_id"].as_str().ok_or("message id")?.to_owned())
}

/// Takes the message back; the status and, when refused, the error's code.
async fn take_back(
    f: &Fixture,
    cookie: &str,
    id: &ConversationId,
    message: &str,
) -> Result<(u16, String)> {
    let path = format!("/api/v1/conversations/{id}/messages/queued/{message}");
    let (status, body) =
        support::call(f, reqwest::Method::DELETE, &path, cookie, (None, None)).await?;
    let code = body["error"]["code"].as_str().unwrap_or_default();
    Ok((status, code.to_owned()))
}

/// What waits, as the person's page reads it: each message's text and state.
async fn waits(f: &Fixture, cookie: &str, id: &ConversationId) -> Result<Vec<(String, String)>> {
    let path = format!("/api/v1/conversations/{id}/messages/queued");
    let listed: Value = f.get(&path, cookie).await?.json().await?;
    let word = |item: &Value, name: &str| item[name].as_str().unwrap_or_default().to_owned();
    Ok(listed["items"]
        .as_array()
        .ok_or("items")?
        .iter()
        .map(|item| (word(item, "text"), word(item, "state")))
        .collect())
}

/// The next turn the runtime is given, answered with a whole short run.
async fn given(f: &Fixture, runtime: &mut Runtime, id: &ConversationId) -> Result<String> {
    match runtime.answered(f, id).await? {
        ClientFrame::UserMessage { text, .. } => Ok(text),
        other => Err(format!("expected a user turn, got {other:?}").into()),
    }
}

/// A task that has answered once, whose sandbox runs on without its runtime's link.
async fn unlinked(f: &Fixture) -> Result<(String, ConversationId)> {
    let (owner, cookie) = f.admin().await?;
    let task = f.conversation(owner.id).await?;
    let mut runtime = f.runtime(&task).await?;
    send(f, &cookie, &task.id, "one").await?;
    assert_eq!(given(f, &mut runtime, &task.id).await?, "one");
    drop(runtime);
    f.until_unlinked(&task.id).await?;
    Ok((cookie, task.id))
}

// TEST: GW-I-595
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_595_a_message_nobody_has_is_taken_back_without_a_link(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = unlinked(f).await?;
        let mut stream = f.stream(&id, &cookie, 3).await?;
        let message = send(f, &cookie, &id, "delete the old drafts").await?;
        assert_eq!(
            waits(f, &cookie, &id).await?,
            [(
                "delete the old drafts".to_owned(),
                "waiting_for_slot".to_owned()
            )]
        );
        assert_eq!(
            take_back(f, &cookie, &id, &message).await?,
            (204, String::new()),
            "nobody has it"
        );
        assert!(waits(f, &cookie, &id).await?.is_empty());
        // An open page is told that nothing waits.
        tokio::time::timeout(support::liveness(), async {
            loop {
                if let (None, ServerFrame::MessageQueue { held, .. }) = stream.next().await?
                    && held.is_empty()
                {
                    return Ok::<_, Box<dyn std::error::Error>>(());
                }
            }
        })
        .await
        .map_err(|_| "an open page never heard of it")??;
        // Its key sent again says what became of it, and sends nothing.
        let again = f
            .action(
                &format!("/api/v1/conversations/{id}/messages"),
                &cookie,
                Some(&key("delete the old drafts")),
                &json!({"text": "delete the old drafts"}),
            )
            .await?;
        assert_eq!(
            again
                .headers()
                .get("x-tqa-execution-status")
                .ok_or("status")?,
            "cancelled"
        );
        // Linked again, the agent hears nothing of it; the next message is its first.
        let mut runtime = f.runtime_for(&id).await?;
        assert!(
            runtime.try_action(QUIET).await?.is_none(),
            "the agent got what was taken back"
        );
        send(f, &cookie, &id, "tidy up instead").await?;
        assert_eq!(given(f, &mut runtime, &id).await?, "tidy up instead");
        Ok(())
    })
    .await
}

// TEST: GW-I-595
/// Only the message that was taken back goes; the other one that waits goes out, once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_595_the_other_waiting_message_still_goes_out_once(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = unlinked(f).await?;
        let first = send(f, &cookie, &id, "first").await?;
        send(f, &cookie, &id, "second").await?;
        assert_eq!(take_back(f, &cookie, &id, &first).await?.0, 204);
        let mut runtime = f.runtime_for(&id).await?;
        assert_eq!(given(f, &mut runtime, &id).await?, "second");
        assert!(runtime.try_action(QUIET).await?.is_none(), "sent twice");
        Ok(())
    })
    .await
}

// TEST: GW-I-595
/// Handed over, it is the agent's: the refusal is true then.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_595_a_message_the_agent_has_is_not_taken_back(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = unlinked(f).await?;
        let mut runtime = f.runtime_for(&id).await?;
        let message = send(f, &cookie, &id, "two").await?;
        assert_eq!(given(f, &mut runtime, &id).await?, "two");
        assert_eq!(
            take_back(f, &cookie, &id, &message).await?,
            (409, "message_sent".to_owned())
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-595
/// The link comes back in the same moment, twenty times: the message is taken back and the agent never gets it, or the
/// agent has it and its person is told so. Never both, never neither.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_595_taking_back_and_handing_over_never_both_happen(pool: PgPool) -> TestResult {
    support::run(pool, async |f| {
        let (cookie, id) = unlinked(f).await?;
        for round in 0..20 {
            let text = format!("race-{round}");
            let message = send(f, &cookie, &id, &text).await?;
            let (linked, taken) = tokio::join!(f.runtime_for(&id), async {
                // From well before the link is there to well after it.
                tokio::time::sleep(Duration::from_millis(round * 5)).await;
                take_back(f, &cookie, &id, &message).await
            });
            let (mut runtime, taken) = (linked?, taken?);
            let next = format!("after-{round}");
            match taken.0 {
                204 => {
                    send(f, &cookie, &id, &next).await?;
                    assert_eq!(given(f, &mut runtime, &id).await?, next, "round {round}");
                }
                409 => assert_eq!(given(f, &mut runtime, &id).await?, text, "{taken:?}"),
                _ => return Err(format!("round {round}: {taken:?}").into()),
            }
            drop(runtime);
            f.until_unlinked(&id).await?;
        }
        Ok(())
    })
    .await
}

// TEST: GW-I-595
/// Its sandbox lives on without the message: its place isn't given to the next task, and an open page isn't told that it
/// is gone. The task is pinned, so that nothing else may end its sandbox either.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_595_a_live_sandbox_keeps_its_place_when_its_message_is_taken_back(
    pool: PgPool,
) -> TestResult {
    use std::sync::atomic::Ordering;
    support::run_configured(pool, None, "[admission]\nslots=1\nper_user=1", async |f| {
        let (cookie, id) = unlinked(f).await?;
        sqlx::query("UPDATE conversations SET pinned=true WHERE id=$1::uuid")
            .bind(id.as_str())
            .execute(&f.pool)
            .await?;
        let (other, others_cookie) = f.member("next@example.invalid").await?;
        let next = f.conversation(other.id).await?.id;
        send(f, &others_cookie, &next, "me too").await?;
        let mut stream = f.stream(&id, &cookie, 3).await?;
        let message = send(f, &cookie, &id, "two").await?;
        assert_eq!(take_back(f, &cookie, &id, &message).await?.0, 204);
        for _ in 0..5 {
            f.gateway.sandboxes().admission_pass_now().await?;
        }
        assert!(
            f.backend.created(&next).is_none(),
            "the one place was given away beside a live sandbox"
        );
        assert_eq!(f.backend.destroys.load(Ordering::SeqCst), 0);
        assert!(f.backend.list_conversations().await?.contains(&id));
        // Until the page hears that nothing waits, and for a moment after it, nobody says that the sandbox is gone.
        let quiet = tokio::time::timeout(QUIET, async {
            loop {
                if let (None, ServerFrame::SessionReady { sandbox, .. }) = stream.next().await? {
                    return Ok::<_, Box<dyn std::error::Error>>(sandbox.state);
                }
            }
        })
        .await;
        if let Ok(state) = quiet {
            assert_ne!(state?, tqa_types::SandboxState::Destroyed);
        }
        // It still works: linked again, it takes the next message.
        let mut runtime = f.runtime_for(&id).await?;
        send(f, &cookie, &id, "three").await?;
        assert_eq!(given(f, &mut runtime, &id).await?, "three");
        Ok(())
    })
    .await
}
