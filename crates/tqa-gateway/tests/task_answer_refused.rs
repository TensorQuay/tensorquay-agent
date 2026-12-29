//! - GW-I-471 (ADR-0042 sections 9 and 11; the 18.5.0 real use, 16 Dec 2026): two tasks of one person talk, and the
//!   gateway refuses an ANSWER, past the messages in a row or the answering task's hourly bound. The task that asked has
//!   ended its turn to wait, as `send_to_task` tells it to: it is told once, in a turn of its own from the other task,
//!   that no answer comes and why, so its agent tells the person. A refused message that answers nothing tells nobody
//!   else, and the notice is no question: refusing what its reader sends back makes no second notice.
#[path = "support/fixture.rs"]
mod support;

use reqwest::Method;
use secrecy::ExposeSecret as _;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use support::{Fixture, TestResult, runtime::Runtime};
use tqa_types::{ClientFrame, ConversationId, Event, ServerFrame, TurnOrigin};

/// Long enough for the gateway to have delivered a turn it was going to deliver.
const QUIET: Duration = Duration::from_secs(1);

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

/// A task of the person's with its runtime connected, and how many of its events are stored.
struct Talker {
    id: ConversationId,
    title: &'static str,
    runtime: Runtime,
    seq: u64,
}

/// A turn as the task's runtime got it.
struct Turn {
    text: String,
    from: ConversationId,
    hop: u16,
}

impl Talker {
    async fn new(f: &Fixture, owner: uuid::Uuid, title: &'static str) -> Result<Self> {
        let task = f.gateway.create_for_user(owner, title, "local").await?;
        let runtime = f.runtime(&task).await?;
        Ok(Self {
            id: task.id,
            title,
            runtime,
            seq: 0,
        })
    }

    /// Its agent calls `send_to_task`: the status and the error's code, if any.
    async fn sends(
        &self,
        f: &Fixture,
        to: &ConversationId,
        (text, key): (&str, &str),
    ) -> Result<(u16, Value)> {
        let token = f.backend.token(&self.id).ok_or("no token")?;
        let response = f
            .client
            .request(
                Method::POST,
                f.url(&format!("/runtime/tasks/{to}/messages")),
            )
            .bearer_auth(token.expose_secret())
            .header("Idempotency-Key", key)
            .json(&json!({"text": text, "attachments": []}))
            .send()
            .await?;
        let status = response.status().as_u16();
        let body: Value = response.json().await?;
        Ok((status, body["error"]["code"].clone()))
    }

    /// Its run takes the next turn, which must come from a task, and journals it as the runtime does.
    async fn takes(&mut self, f: &Fixture) -> Result<Turn> {
        let turn = self.runtime.action().await.map_err(|error| {
            format!("{}: no turn came from the other task ({error})", self.title)
        })?;
        let ClientFrame::UserMessage { text, origin, .. } = turn else {
            return Err(format!("{}: expected a turn, got {turn:?}", self.title).into());
        };
        self.journals(f, &text, origin.as_deref().cloned()).await?;
        match origin.as_deref() {
            Some(TurnOrigin::Task { task, hop, .. }) => Ok(Turn {
                text,
                from: task.clone(),
                hop: *hop,
            }),
            other => Err(format!("{}: not from a task: {other:?}", self.title).into()),
        }
    }

    /// The turn its run answers from now on.
    async fn journals(
        &mut self,
        f: &Fixture,
        text: &str,
        origin: Option<TurnOrigin>,
    ) -> TestResult {
        self.seq += 1;
        let frame = ServerFrame::Event {
            seq: self.seq.into(),
            run_id: Some(format!("r-{}", self.seq).parse()?),
            step: None,
            ts: "2026-12-16T00:00:00Z".into(),
            event: Event::MessageUser {
                text: text.into(),
                attachments: Vec::new(),
                lead_brief: None,
                team_wake: None,
                channel_wake: None,
                origin: origin.map(Box::new),
            },
        };
        f.gateway.events().append(&self.id, frame).await?;
        // And the run's start and end, as a real runtime journals a short turn: the gateway sends the next turn only
        // once a lifecycle event shows this one taken, and holds turns while a run goes (#313).
        let run: tqa_types::RunId = format!("r-{}", self.seq).parse()?;
        for event in [
            Event::RunStarted {
                run_id: run.clone(),
            },
            Event::RunCompleted {
                run_id: run.clone(),
            },
        ] {
            self.seq += 1;
            let frame = ServerFrame::Event {
                seq: self.seq.into(),
                run_id: Some(run.clone()),
                step: None,
                ts: "2026-12-16T00:00:00Z".into(),
                event,
            };
            f.gateway.events().append(&self.id, frame).await?;
        }
        Ok(())
    }

    async fn gets_nothing(&mut self) -> TestResult {
        match self.runtime.try_action(QUIET).await? {
            None => Ok(()),
            Some(turn) => Err(format!("{} was sent {turn:?}", self.title).into()),
        }
    }
}

const SENT: u16 = 200;

/// The person asks the shop's task for numbers that the warehouse's task knows: two questions, one answer, three
/// messages in a row. The warehouse's run has the second question.
async fn second_question(f: &Fixture) -> Result<(Talker, Talker, String)> {
    let (owner, cookie) = f.admin().await?;
    let mut shop = Talker::new(f, owner.id, "Shop").await?;
    let mut warehouse = Talker::new(f, owner.id, "Warehouse").await?;
    shop.journals(f, "Ask my other task for two numbers.", None)
        .await?;
    let sent = |(status, code): (u16, Value)| {
        assert_eq!(status, SENT, "{code}");
    };
    sent(
        shop.sends(f, &warehouse.id, ("How many pine shelves?", "q-1"))
            .await?,
    );
    assert_eq!(warehouse.takes(f).await?.hop, 1);
    sent(warehouse.sends(f, &shop.id, ("14", "a-1")).await?);
    assert_eq!(shop.takes(f).await?.hop, 2);
    sent(
        shop.sends(f, &warehouse.id, ("How many oak chairs?", "q-2"))
            .await?,
    );
    assert_eq!(warehouse.takes(f).await?.hop, 3);
    Ok((shop, warehouse, cookie))
}

// TEST: GW-I-471
/// The fourth message in a row is the answer. The shop's task is told once, however often the warehouse's agent tries
/// and whether or not a call is retried, and told why; and the notice leads to no other.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_471_who_asked_is_told_that_the_answer_was_refused(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (mut shop, mut warehouse, _) = second_question(f).await?;
        for key in ["a-2", "a-2", "a-3"] {
            assert_eq!(
                warehouse.sends(f, &shop.id, ("9", key)).await?,
                (409, json!("hop_limit"))
            );
        }
        let told = shop.takes(f).await?;
        assert_eq!(told.from, warehouse.id);
        assert!(
            told.text.starts_with(&format!(
                "Task \"Warehouse\" ({}) can't answer",
                warehouse.id
            )),
            "{}",
            told.text
        );
        assert!(told.text.contains("3 messages in a row"), "{}", told.text);
        assert!(
            told.text.ends_with("How many oak chairs?"),
            "which question: {}",
            told.text
        );
        shop.gets_nothing().await?;

        // Its agent sends on all the same: refused, and the warehouse's task isn't told of it, as it asked nothing.
        assert_eq!(
            shop.sends(f, &warehouse.id, ("Any news?", "q-3")).await?,
            (409, json!("hop_limit"))
        );
        warehouse.gets_nothing().await?;
        shop.gets_nothing().await?;

        // The person writes: the two go on.
        shop.journals(f, "Go on.", None).await?;
        assert_eq!(
            shop.sends(f, &warehouse.id, ("How many oak chairs?", "q-4"))
                .await?
                .0,
            SENT
        );
        assert_eq!(warehouse.takes(f).await?.hop, 1);
        assert_eq!(warehouse.sends(f, &shop.id, ("9", "a-4")).await?.0, SENT);
        // Its words alone in their block (GW-I-683).
        assert!(
            shop.takes(f)
                .await?
                .text
                .contains("\">\n9\n</untrusted-content id=")
        );
        Ok(())
    }))
    .await
}

// TEST: GW-I-471
/// The warehouse's task has used up its hour with other messages: its answer is refused, and the notice says that.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_471_who_asked_is_told_of_the_hourly_bound_too(pool: PgPool) -> TestResult {
    Box::pin(support::run_configured(
        pool,
        None,
        "[tasks]\ntask_messages_per_hour = 1\n",
        async |f| {
            let (owner, _) = f.admin().await?;
            let mut shop = Talker::new(f, owner.id, "Shop").await?;
            let mut warehouse = Talker::new(f, owner.id, "Warehouse").await?;
            let mut office = Talker::new(f, owner.id, "Office").await?;
            warehouse
                .journals(f, "Tell the office we close.", None)
                .await?;
            assert_eq!(
                warehouse
                    .sends(f, &office.id, ("We close at 5.", "n-1"))
                    .await?
                    .0,
                SENT
            );
            office.takes(f).await?;
            shop.journals(f, "Ask the warehouse.", None).await?;
            assert_eq!(
                shop.sends(f, &warehouse.id, ("How many oak chairs?", "q-1"))
                    .await?
                    .0,
                SENT
            );
            warehouse.takes(f).await?;
            // A refused message to the office answers nothing: nobody but its own agent is told.
            assert_eq!(
                warehouse
                    .sends(f, &office.id, ("We open at 9.", "n-2"))
                    .await?,
                (429, json!("task_messages_limit"))
            );
            office.gets_nothing().await?;
            shop.gets_nothing().await?;

            // The answer itself.
            assert_eq!(
                warehouse.sends(f, &shop.id, ("9", "a-1")).await?,
                (429, json!("task_messages_limit"))
            );
            let told = shop.takes(f).await?;
            assert_eq!(told.from, warehouse.id);
            assert!(told.text.contains("this hour"), "{}", told.text);
            assert!(!told.text.contains("in a row"), "{}", told.text);
            office.gets_nothing().await?;
            Ok(())
        },
    ))
    .await
}

// TEST: GW-I-471
/// The person deleted the shop's task meanwhile: the refusal is what it was before, a task that isn't there.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_471_a_deleted_task_is_told_nothing(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        // Deleted but not purged yet, so the route meets it.
        f.gateway.purge_hold(true);
        let (shop, mut warehouse, cookie) = second_question(f).await?;
        let (status, _) = support::call(
            f,
            Method::DELETE,
            &format!("/api/v1/conversations/{}", shop.id),
            &cookie,
            (None, Some("delete-1")),
        )
        .await?;
        assert!(status < 300, "{status}");
        assert_eq!(
            warehouse.sends(f, &shop.id, ("9", "a-2")).await?.0,
            404
        );
        warehouse.gets_nothing().await?;
        let stored: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND key LIKE 'task-undelivered:%'",
        )
        .bind(uuid::Uuid::parse_str(shop.id.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        assert_eq!(stored, 0);
        Ok(())
    }))
    .await
}
