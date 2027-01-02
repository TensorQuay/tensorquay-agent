//! GW-I-618 to GW-I-623: a task whose run fails is woken again after a growing pause (at the next look, 1, 5, then every
//! 15 minutes), never at each look: a team's lead, a helper and a channel's agent. A new message or another model wakes
//! it at once, a gateway restart changes nothing, and who reads about it is told once.
#[path = "support/agent_team.rs"]
mod agent_team;
#[path = "support/channel_agent.rs"]
mod channel_agent;
#[path = "support/fixture.rs"]
mod support;
use agent_team::{ENABLED, Team, read, send, seqs, team, wakes};
use channel_agent::{Agent, channel, notices, post, text};
use reqwest::Method;
use serde_json::json;
use sqlx::PgPool;
use std::sync::atomic::Ordering;
use support::{Fixture, TestResult, call};
use tqa_types::{ConversationId, ErrorCode, Event, ServerFrame};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Makes what `task` stored, and every message so far, `seconds` older: the pauses are counted from the stored times.
async fn later(f: &Fixture, task: &ConversationId, seconds: u32) -> TestResult {
    let task = Uuid::parse_str(task.as_str())?;
    for statement in [
        "UPDATE events SET created_at = created_at - make_interval(secs => $1) WHERE conversation_id = $2",
        "UPDATE channel_messages SET created_at = created_at - make_interval(secs => $1) WHERE $2::uuid IS NOT NULL",
    ] {
        sqlx::query(statement)
            .bind(f64::from(seconds))
            .bind(task)
            .execute(&f.pool)
            .await?;
    }
    Ok(())
}

/// Waits until no turn of `task` is queued any more: its runtime has the last wake.
async fn handed_over(f: &Fixture, task: &ConversationId) -> TestResult {
    let until = tokio::time::Instant::now() + support::liveness();
    loop {
        let queued: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM idempotency WHERE conversation_id = $1 AND execution_status <> 'delivered' \
             AND key LIKE 'team-wake:%'",
        )
        .bind(Uuid::parse_str(task.as_str())?)
        .fetch_one(&f.pool)
        .await?;
        if queued == 0 {
            return Ok(());
        }
        if tokio::time::Instant::now() >= until {
            return Err("the wake wasn't handed over".into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// A task's runs as its runtime reports them: the next free sequence, and how many ran.
struct Runs<'a> {
    task: &'a ConversationId,
    seq: u64,
    ran: u32,
}

impl Runs<'_> {
    /// Its next run starts; answers its id.
    async fn start(&mut self, f: &Fixture) -> Result<String> {
        self.ran += 1;
        let run = format!("r-again-{}", self.ran);
        self.seq += 1;
        f.gateway
            .events()
            .append(self.task, support::started(self.seq, &run)?)
            .await?;
        Ok(run)
    }

    async fn end(&mut self, f: &Fixture, run: &str, event: Event) -> TestResult {
        self.seq += 1;
        let frame = ServerFrame::Event {
            seq: self.seq.into(),
            run_id: Some(run.parse()?),
            step: None,
            ts: "2026-01-01T00:00:00Z".into(),
            event,
        };
        f.gateway.events().append(self.task, frame).await?;
        Ok(())
    }

    /// The run `run` fails: its model's server refuses the key.
    async fn refused(&mut self, f: &Fixture, run: &str) -> TestResult {
        let event = Event::RunFailed {
            run_id: run.parse()?,
            reason: "http 401".into(),
            too_long: None,
            code: ErrorCode::ProviderError,
            provider_code: None,
            failure: None,
            provider_message: None,
        };
        self.end(f, run, event).await
    }

    /// Its last wake was handed over, and the run it starts fails.
    async fn fails(&mut self, f: &Fixture) -> TestResult {
        handed_over(f, self.task).await?;
        let run = self.start(f).await?;
        self.refused(f, &run).await
    }

    /// The team's passes with `seconds` between them: in which of them the task was woken. Each woken run fails.
    async fn looks(&mut self, f: &Fixture, passes: u32, seconds: u32) -> Result<Vec<u32>> {
        let mut woken = Vec::new();
        for pass in 1..=passes {
            later(f, self.task, seconds).await?;
            let had = wakes(f, self.task).await?.len();
            f.gateway.reconcile_agent_teams_now().await?;
            if wakes(f, self.task).await?.len() > had {
                woken.push(pass);
                self.fails(f).await?;
            }
        }
        Ok(woken)
    }
}

/// A team whose researcher reported while the lead's first run went, which then failed: one failure, a report unread.
async fn lead_failed(f: &Fixture) -> Result<(Team, u64)> {
    let t = team(f).await?;
    f.gateway.agent_teams_hold(true);
    let report = json!({"type": "report", "text": "The books are kept."});
    let (status, answer) = send(f, &t.researcher.1, "r-2:c-1", &report).await?;
    assert_eq!(status, 201, "{answer}");
    // The post's own look at who to wake finds the lead at work; it is over before the run fails.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let mut lead = lead(&t);
    lead.refused(f, "r-1").await?;
    Ok((t, answer["seq"].as_u64().ok_or("seq")?))
}

/// The lead's runs after its first, `r-1`, which started at sequence 1.
fn lead(t: &Team) -> Runs<'_> {
    Runs {
        task: &t.lead.0,
        seq: 1,
        ran: 0,
    }
}

// TEST: GW-I-618
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_618_ten_minutes_of_a_refused_key_wake_a_lead_three_times(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let (t, _) = lead_failed(f).await?;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        // A pass every 15 s for ten minutes: before, each of the forty woke it. The next pass, 1 and 5 minutes later.
        assert_eq!(lead.looks(f, 40, 15).await?, [1, 5, 25]);
        // From then on every 15 minutes.
        assert_eq!(lead.looks(f, 4, 450).await?, [2, 4]);
        Ok(())
    })
    .await
}

// TEST: GW-I-619
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_619_after_a_short_outage_the_lead_goes_on_at_the_next_look(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let (t, first) = lead_failed(f).await?;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(
            wakes(f, &t.lead.0).await?.len(),
            1,
            "at the next look, as before"
        );
        handed_over(f, &t.lead.0).await?;
        let run = lead.start(f).await?;
        let call_id = format!("{run}:c-1");
        let (status, answer) = read(f, &t.lead.1, (&call_id, &run)).await?;
        assert_eq!(
            (status, seqs(&answer)),
            (200, vec![first]),
            "the report waited"
        );
        lead.seq += 1;
        f.gateway
            .events()
            .append(&t.lead.0, agent_team::result(lead.seq, &run, "c-1")?)
            .await?;
        let run_id = run.parse()?;
        lead.end(f, &run, Event::RunCompleted { run_id }).await?;
        // A run that went well ends the row: the next failure is a first one again.
        let report = json!({"type": "report", "text": "One more."});
        assert_eq!(send(f, &t.researcher.1, "r-2:c-2", &report).await?.0, 201);
        agent_team::wakes_settle(f, &t.lead.0, 2).await?;
        lead.fails(f).await?;
        assert_eq!(lead.looks(f, 1, 15).await?, [1]);
        Ok(())
    })
    .await
}

// TEST: GW-I-620
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_620_a_new_message_another_model_or_a_repaired_one_wakes_the_lead_at_once(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let (t, _) = lead_failed(f).await?;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        assert_eq!(lead.looks(f, 40, 15).await?.len(), 3, "it pauses for 15 minutes now");
        // A helper's new report.
        let had = wakes(f, &t.lead.0).await?.len();
        let report = json!({"type": "report", "text": "One more."});
        assert_eq!(send(f, &t.researcher.1, "r-2:c-2", &report).await?.0, 201);
        assert_eq!(agent_team::wakes_settle(f, &t.lead.0, had + 1).await?.len(), had + 1);
        lead.fails(f).await?;
        assert!(lead.looks(f, 1, 15).await?.is_empty(), "once for the new message");
        // Its model is repaired: the administrator changes the route, then the value of its key.
        let admin = async |method: Method, path: &str, body: serde_json::Value| -> TestResult {
            let path = format!("/api/v1/{path}");
            let key = Uuid::now_v7().to_string();
            let (status, answer) =
                call(f, method, &path, &t.cookie, (Some(body), Some(&key))).await?;
            assert!((200..300).contains(&status), "{path}: {status} {answer}");
            Ok(())
        };
        let route = json!({"protocol": "openai_chat", "base_url": "https://other.example/v1", "model": "fixture",
            "auth": {"kind": "bearer"}, "key_ref": "secrets/other"});
        admin(Method::PUT, "admin/secrets/other", json!({"value": "a-test-key-of-this-case"})).await?;
        let consumers = json!({"consumers": [{"kind": "route", "name": "other"}], "version": 1});
        admin(Method::PUT, "admin/secrets/other/consumers", consumers).await?;
        admin(Method::PUT, "admin/routes/other", route).await?;
        // Another model for the lead: at once, and the row of failures starts anew with it.
        let task = format!("conversations/{}", t.lead.0);
        admin(Method::PATCH, &task, json!({"route": "other"})).await?;
        assert_eq!(lead.looks(f, 6, 15).await?, [1, 2, 6], "at once, at the next look, a minute later");
        assert!(lead.looks(f, 1, 15).await?.is_empty());
        let version: i64 = sqlx::query_scalar("SELECT version FROM secrets WHERE ref = 'secrets/other'")
            .fetch_one(&f.pool)
            .await?;
        let value = json!({"value": "another-test-key-of-this-case", "version": version});
        admin(Method::PUT, "admin/secrets/other", value).await?;
        assert_eq!(lead.looks(f, 1, 1).await?, [1], "its key has another value");
        // The person's own message goes as ever, in the longest pause too: it is no wake.
        let path = format!("/api/v1/conversations/{}/messages", t.lead.0);
        let message = json!({"text": "Go on, please.", "attachments": []});
        let (status, answer) =
            call(f, Method::POST, &path, &t.cookie, (Some(message), Some("person-1"))).await?;
        assert!((200..300).contains(&status), "{status} {answer}");
        Ok(())
    })
    .await
}

// TEST: GW-I-620
/// A model's server may hang for minutes before it fails. Who writes meanwhile isn't in that run: one more run goes for
/// that message at once, and only one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_620_a_report_in_the_middle_of_a_failing_run_gets_one_run_at_once(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let (t, _) = lead_failed(f).await?;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        assert_eq!(lead.looks(f, 40, 15).await?.len(), 3);
        later(f, &t.lead.0, 900).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        handed_over(f, &t.lead.0).await?;
        let run = lead.start(f).await?;
        later(f, &t.lead.0, 60).await?;
        let report = json!({"type": "report", "text": "One more, while you hang."});
        assert_eq!(send(f, &t.researcher.1, "r-2:c-2", &report).await?.0, 201);
        later(f, &t.lead.0, 60).await?;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        lead.refused(f, &run).await?;
        assert_eq!(
            lead.looks(f, 20, 15).await?,
            [1],
            "at once, then the long pause again"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-620
/// The model is repaired while a run still hangs on the old one: that run's failure is the first of a new row.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_620_a_model_repaired_in_the_middle_of_a_failing_run_counts_anew(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let (t, _) = lead_failed(f).await?;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        assert_eq!(lead.looks(f, 40, 15).await?.len(), 3);
        later(f, &t.lead.0, 900).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        handed_over(f, &t.lead.0).await?;
        let run = lead.start(f).await?;
        let version: i64 =
            sqlx::query_scalar("SELECT version FROM model_routes WHERE name = 'local'")
                .fetch_one(&f.pool)
                .await?;
        let route = json!({"protocol": "openai_chat", "base_url": "https://models.example/v1", "model": "repaired",
            "auth": {"kind": "none"}, "version": version});
        let path = "/api/v1/admin/routes/local";
        let (status, answer) =
            call(f, Method::PUT, path, &t.cookie, (Some(route), Some("repair-1"))).await?;
        assert_eq!(status, 200, "{answer}");
        lead.refused(f, &run).await?;
        // As after any first failure: the next look, then a minute's pause. Were the old failures counted, none of the six.
        assert_eq!(lead.looks(f, 6, 15).await?, [1, 5]);
        Ok(())
    })
    .await
}

// TEST: GW-I-621
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_621_a_gateway_restart_keeps_the_pause_and_the_helpers_report(
    pool: PgPool,
) -> TestResult {
    support::run_restarting_with(pool, None, ENABLED, async |f| {
        let (t, report) = lead_failed(f).await?;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        assert_eq!(lead.looks(f, 40, 15).await?.len(), 3);
        let had = wakes(f, &t.lead.0).await?.len();
        f.restart().await?;
        f.gateway.agent_teams_hold(true);
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(
            wakes(f, &t.lead.0).await?.len(),
            had,
            "the pause goes on: it is read from what is stored"
        );
        later(f, &t.lead.0, 900).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(
            wakes(f, &t.lead.0).await?.len(),
            had + 1,
            "then it is woken"
        );
        let run = lead.start(f).await?;
        let (status, answer) = read(f, &t.lead.1, (&format!("{run}:c-1"), &run)).await?;
        assert_eq!(
            (status, seqs(&answer)),
            (200, vec![report]),
            "the report is still there"
        );
        Ok(())
    })
    .await
}

// TEST: GW-I-622
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_622_a_channels_agent_pauses_and_its_channel_gets_one_line(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut analyst = Agent::new(f, owner.id, "Pricing analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&analyst, "member")]).await?;
        post(f, &cookie, &id, text("What should we charge?"), None).await?;
        // The wake, the next look, then a minute later: every run fails before it reads.
        for (failure, pause) in [(1, 0), (2, 60), (3, 300)] {
            analyst.woken(f, &id, 0).await?;
            analyst.start(f).await?;
            analyst.fail(f).await?;
            assert_eq!(
                notices(f, &id, "woken_run_failed").await?,
                1,
                "failure {failure}: one line for the row"
            );
            if pause > 0 {
                f.gateway.channel_wakes_now().await?;
                analyst.quiet(f).await?;
                later(f, &analyst.id, pause).await?;
            }
        }
        // The third pause is over: its wake comes, and fails too. Now it waits for 15 minutes.
        analyst.woken(f, &id, 0).await?;
        analyst.start(f).await?;
        analyst.fail(f).await?;
        f.gateway.channel_wakes_now().await?;
        analyst.quiet(f).await?;
        // A new message wakes it at once, and its failure is said: the person who wrote hears of it.
        post(f, &cookie, &id, text("Are you there?"), None).await?;
        analyst.woken(f, &id, 0).await?;
        analyst.start(f).await?;
        analyst.fail(f).await?;
        assert_eq!(notices(f, &id, "woken_run_failed").await?, 2);
        Ok(())
    }))
    .await
}

// TEST: GW-I-622
/// As for a lead: a post in the middle of a failing run gets one run at once, and its writer one line.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_622_a_post_in_the_middle_of_a_failing_run_gets_one_run_at_once(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut analyst = Agent::new(f, owner.id, "Pricing analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&analyst, "member")]).await?;
        post(f, &cookie, &id, text("What should we charge?"), None).await?;
        analyst.woken(f, &id, 0).await?;
        analyst.start(f).await?;
        analyst.fail(f).await?;
        analyst.woken(f, &id, 0).await?;
        analyst.start(f).await?;
        later(f, &analyst.id, 60).await?;
        post(f, &cookie, &id, text("Are you there?"), None).await?;
        later(f, &analyst.id, 30).await?;
        analyst.fail(f).await?;
        assert_eq!(
            notices(f, &id, "woken_run_failed").await?,
            2,
            "who wrote meanwhile is told"
        );
        // Two failures in a row pause for a minute; the post in the middle of the second doesn't wait for that.
        analyst.woken(f, &id, 0).await?;
        analyst.start(f).await?;
        analyst.fail(f).await?;
        f.gateway.channel_wakes_now().await?;
        analyst.quiet(f).await?;
        assert_eq!(notices(f, &id, "woken_run_failed").await?, 2, "once");
        Ok(())
    }))
    .await
}

// TEST: GW-I-623
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_623_a_helper_that_keeps_failing_is_told_to_its_lead_once(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        f.gateway.agent_teams_hold(true);
        let assign = async |key: &str| -> TestResult {
            let body = json!({"type": "assign", "to": "researcher", "text": "Please try once more."});
            let (status, answer) = send(f, &t.lead.1, key, &body).await?;
            assert_eq!(status, 201, "{answer}");
            Ok(())
        };
        let told = async || -> Result<i64> {
            Ok(sqlx::query_scalar(
                "SELECT count(*) FROM channel_messages m JOIN agent_teams t ON t.channel_id = m.channel_id \
                 WHERE t.id = $1 AND m.body->>'kind' = 'member_failed'",
            )
            .bind(t.id)
            .fetch_one(&f.pool)
            .await?)
        };
        assign("r-1:c-1").await?;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let mut helper = Runs { task: &t.researcher.0, seq: 1, ran: 0 };
        helper.refused(f, "r-2").await?;
        assert_eq!(helper.looks(f, 40, 15).await?, [1, 5, 25], "a helper pauses as a lead does");
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(told().await?, 1, "four failures, one notice");
        // The lead asks again: at once, and it hears that this failed too.
        let had = wakes(f, &t.researcher.0).await?.len();
        assign("r-1:c-2").await?;
        assert_eq!(agent_team::wakes_settle(f, &t.researcher.0, had + 1).await?.len(), had + 1);
        helper.fails(f).await?;
        f.gateway.reconcile_agent_teams_now().await?;
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(told().await?, 2);
        Ok(())
    })
    .await
}

/// When the page of `task` says that its next try comes; none when it says nothing.
async fn next_try(
    f: &Fixture,
    cookie: &str,
    task: &ConversationId,
) -> Result<Option<time::OffsetDateTime>> {
    let path = format!("/api/v1/conversations/{task}/messages/queued");
    let (status, answer) = call(f, Method::GET, &path, cookie, (None, None)).await?;
    assert_eq!(status, 200, "{answer}");
    Ok(match answer.get("next_try_at") {
        Some(at) => Some(time::OffsetDateTime::parse(
            at.as_str().ok_or("a time")?,
            &time::format_description::well_known::Rfc3339,
        )?),
        None => None,
    })
}

/// How long after the last failure of `task` its next try is said to come, in seconds.
async fn pause_said(f: &Fixture, cookie: &str, task: &ConversationId) -> Result<Option<i64>> {
    let failed: time::OffsetDateTime = sqlx::query_scalar(
        "SELECT max(created_at) FROM events WHERE conversation_id = $1 AND lifecycle = 'run.failed'",
    )
    .bind(Uuid::parse_str(task.as_str())?)
    .fetch_one(&f.pool)
    .await?;
    Ok(next_try(f, cookie, task)
        .await?
        .map(|at| (at - failed).whole_seconds()))
}

// TEST: GW-I-635
/// The time a lead's page names is the one it is woken at, also after a restart. None while a wake is on its way, for a
/// new message, and once the team has ended.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_635_a_leads_page_names_the_time_it_is_really_woken(pool: PgPool) -> TestResult {
    support::run_restarting_with(pool, None, ENABLED, async |f| {
        let (t, _) = lead_failed(f).await?;
        let id = &t.lead.0;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        assert_eq!(pause_said(f, &t.cookie, id).await?, None, "the next look");
        for pause in [60_u32, 300, 900, 900] {
            f.gateway.reconcile_agent_teams_now().await?;
            assert_eq!(
                pause_said(f, &t.cookie, id).await?,
                None,
                "it is on its way"
            );
            lead.fails(f).await?;
            let said = pause_said(f, &t.cookie, id).await?;
            assert_eq!(said, Some(i64::from(pause)));
            let had = wakes(f, id).await?.len();
            later(f, id, pause - 20).await?;
            f.gateway.reconcile_agent_teams_now().await?;
            assert_eq!(wakes(f, id).await?.len(), had, "{pause}: not before");
            later(f, id, 20).await?;
            assert_eq!(pause_said(f, &t.cookie, id).await?, None, "{pause}: over");
        }
        f.gateway.reconcile_agent_teams_now().await?;
        lead.fails(f).await?;
        f.restart().await?;
        f.gateway.agent_teams_hold(true);
        f.forget_runtime(id)?;
        let _again = f.runtime_of_sandbox(id).await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, Some(900), "a restart");

        let had = wakes(f, id).await?.len();
        let report = json!({"type": "report", "text": "One more."});
        assert_eq!(send(f, &t.researcher.1, "r-2:c-2", &report).await?.0, 201);
        assert_eq!(pause_said(f, &t.cookie, id).await?, None, "a new message");
        agent_team::wakes_settle(f, id, had + 1).await?;
        lead.fails(f).await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, Some(900));
        agent_team::end(f, t.id).await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, None, "the team ended");
        Ok(())
    })
    .await
}

// TEST: GW-I-753
/// The person goes back to before the runs that failed (found by reading on 30 Dec 2026): they pause no wake any more, and the
/// page names no next try. Left out only in part, those that are still in count.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_753_failed_runs_that_are_left_out_pause_no_wake(pool: PgPool) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let (t, _) = lead_failed(f).await?;
        let id = &t.lead.0;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        for _ in 0..2 {
            later(f, id, 60).await?;
            f.gateway.reconcile_agent_teams_now().await?;
            lead.fails(f).await?;
        }
        assert_eq!(pause_said(f, &t.cookie, id).await?, Some(300), "control");
        let leave_out = async |from: u64| -> TestResult {
            sqlx::query("UPDATE conversations SET left_out = $2 WHERE id = $1")
                .bind(Uuid::parse_str(id.as_str())?)
                .bind(json!([{"from": from, "through": lead.seq}]))
                .execute(&f.pool)
                .await?;
            Ok(())
        };
        let had = wakes(f, id).await?.len();
        // Two events each: the first run's failure stays, whose pause is the next look, and it is over.
        leave_out(3).await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, None, "one is left");
        leave_out(1).await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, None, "none is left");
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(wakes(f, id).await?.len(), had + 1, "woken at once");
        Ok(())
    })
    .await
}

// TEST: GW-I-753
/// Only failures stop counting as they are left out: a run that ended well ends the row of failures before it, also when the
/// person goes back to before that one.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_753_a_good_run_that_is_left_out_still_ends_the_row_of_failures(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let (t, _) = lead_failed(f).await?;
        let id = &t.lead.0;
        let mut lead = Runs { seq: 2, ..lead(&t) };
        lead.fails(f).await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, Some(60), "control");
        let from = lead.seq + 1;
        let run = lead.start(f).await?;
        let run_id = run.parse()?;
        lead.end(f, &run, Event::RunCompleted { run_id }).await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, None, "it went well");
        sqlx::query("UPDATE conversations SET left_out = $2 WHERE id = $1")
            .bind(Uuid::parse_str(id.as_str())?)
            .bind(json!([{"from": from, "through": lead.seq}]))
            .execute(&f.pool)
            .await?;
        assert_eq!(
            pause_said(f, &t.cookie, id).await?,
            None,
            "the failures before it count again"
        );
        lead.fails(f).await?;
        assert_eq!(
            pause_said(f, &t.cookie, id).await?,
            None,
            "one new failure is the third in a row"
        );
        let had = wakes(f, id).await?.len();
        f.gateway.reconcile_agent_teams_now().await?;
        assert_eq!(wakes(f, id).await?.len(), had + 1, "the next look wakes it");
        Ok(())
    })
    .await
}

// TEST: GW-I-635
/// A channel's agent too, and nobody whom the gateway doesn't wake: an agent whose channel has spent its budget, a
/// helper past its team's share, a person's own task.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_635_a_channels_agent_too_and_never_one_that_isnt_woken(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut analyst = Agent::new(f, owner.id, "Pricing analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&analyst, "member")]).await?;
        post(f, &cookie, &id, text("What should we charge?"), None).await?;
        for said in [None, Some(60)] {
            analyst.woken(f, &id, 0).await?;
            analyst.start(f).await?;
            analyst.fail(f).await?;
            assert_eq!(pause_said(f, &cookie, &analyst.id).await?, said);
        }
        sqlx::query("UPDATE channels SET budget = 1, spent_tokens = 1 WHERE id::text = $1")
            .bind(&id)
            .execute(&f.pool)
            .await?;
        assert_eq!(
            pause_said(f, &cookie, &analyst.id).await?,
            None,
            "no budget"
        );

        let own = f.conversation(owner.id).await?.id;
        let mut runs = Runs {
            task: &own,
            seq: 0,
            ran: 0,
        };
        for _ in 0..3 {
            let run = runs.start(f).await?;
            runs.refused(f, &run).await?;
        }
        assert_eq!(pause_said(f, &cookie, &own).await?, None, "a person's own");
        Ok(())
    }))
    .await
}

// TEST: GW-I-635
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_635_a_helper_past_its_share_of_the_budget_has_no_next_try(
    pool: PgPool,
) -> TestResult {
    support::run_configured(pool, None, ENABLED, async |f| {
        let t = team(f).await?;
        f.gateway.agent_teams_hold(true);
        let body = json!({"type": "assign", "to": "researcher", "text": "Please try once more."});
        assert_eq!(send(f, &t.lead.1, "r-1:c-1", &body).await?.0, 201);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let id = &t.researcher.0;
        let mut helper = Runs {
            task: id,
            seq: 1,
            ran: 0,
        };
        helper.refused(f, "r-2").await?;
        assert_eq!(helper.looks(f, 1, 15).await?, [1]);
        assert_eq!(pause_said(f, &t.cookie, id).await?, Some(60));
        sqlx::query("UPDATE agent_teams SET spent_tokens = token_budget WHERE id = $1")
            .bind(t.id)
            .execute(&f.pool)
            .await?;
        assert_eq!(pause_said(f, &t.cookie, id).await?, None);
        Ok(())
    })
    .await
}

// TEST: GW-I-847
/// A channel's wake whose environment didn't start went with that start, and its key kept every later post from waking the
/// agent: it goes again at the next look, then after a growing pause, and a new post brings it at once.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_847_a_channels_wake_dropped_with_a_failed_start_goes_again(
    pool: PgPool,
) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut analyst = Agent::new(f, owner.id, "Pricing analyst").await?;
        let id = channel(f, &cookie, "pricing", &[(&analyst, "member")]).await?;
        f.backend.fail_create.store(true, Ordering::SeqCst);
        post(f, &cookie, &id, text("What should we charge?"), None).await?;
        dropped_wake(f, &analyst.id).await?;
        // Not at every look; half a minute later it is tried again.
        let tried = f.backend.creates.load(Ordering::SeqCst);
        for _ in 0..3 {
            f.gateway.channel_wakes_now().await?;
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        assert_eq!(f.backend.creates.load(Ordering::SeqCst), tried, "not at every look");
        sqlx::query(
            "UPDATE idempotency SET updated_at = updated_at - interval '31 seconds' WHERE conversation_id = $1",
        )
        .bind(analyst.uuid)
        .execute(&f.pool)
        .await?;
        f.gateway.channel_wakes_now().await?;
        let until = tokio::time::Instant::now() + support::liveness();
        while f.backend.creates.load(Ordering::SeqCst) == tried {
            assert!(tokio::time::Instant::now() < until, "it was never tried again");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        dropped_wake(f, &analyst.id).await?;
        // A new post doesn't wait for the pause.
        f.backend.fail_create.store(false, Ordering::SeqCst);
        post(f, &cookie, &id, text("Are you there?"), None).await?;
        analyst.woken(f, &id, 0).await?;
        Ok(())
    }))
    .await
}

// TEST: GW-I-847
/// An engine that is away fails many tasks in one moment. Their tries don't come in one moment again: a few at a time.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_847_the_tries_of_many_tasks_are_spread(pool: PgPool) -> TestResult {
    Box::pin(support::run(pool, async |f| {
        let (owner, cookie) = f.admin().await?;
        let mut agents = Vec::new();
        for n in 1..=7 {
            agents.push(Agent::new(f, owner.id, &format!("Agent {n}")).await?);
        }
        let members: Vec<(&Agent, &str)> = agents.iter().map(|agent| (agent, "member")).collect();
        let id = channel(f, &cookie, "pricing", &members).await?;
        f.backend.fail_create.store(true, Ordering::SeqCst);
        post(f, &cookie, &id, text("What should we charge?"), None).await?;
        for agent in &agents {
            dropped_wake(f, &agent.id).await?;
        }
        let tried = f.backend.creates.load(Ordering::SeqCst);
        sqlx::query("UPDATE idempotency SET updated_at = updated_at - interval '31 seconds' WHERE key LIKE 'channel-wake:%'")
            .execute(&f.pool)
            .await?;
        f.gateway.channel_wakes_now().await?;
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        assert_eq!(f.backend.creates.load(Ordering::SeqCst) - tried, 4, "of seven that are due");
        Ok(())
    }))
    .await
}

/// Waits until `task`'s one channel wake was dropped with its start.
async fn dropped_wake(f: &Fixture, task: &ConversationId) -> TestResult {
    let until = tokio::time::Instant::now() + support::liveness();
    loop {
        let wakes: Vec<String> = sqlx::query_scalar(
            "SELECT execution_status FROM idempotency WHERE conversation_id = $1 AND key LIKE 'channel-wake:%'",
        )
        .bind(Uuid::parse_str(task.as_str())?)
        .fetch_all(&f.pool)
        .await?;
        if wakes == ["failed"] {
            return Ok(());
        }
        if tokio::time::Instant::now() >= until {
            return Err(format!("not one dropped wake: {wakes:?}").into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}
