//! GW-I-850: that a member's environment didn't start is told once for each start, whoever comes first: the failing start
//! itself or the members' sweep, which read the member just before.
use super::{By, dropped};
use sqlx::PgPool;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A member at work in a running team, whose first turn is stored as `status`.
pub(crate) async fn member(pool: &PgPool, status: &str) -> Result<Uuid, sqlx::Error> {
    let [user, workspace, lead_task, member, channel, team] = [(); 6].map(|()| Uuid::now_v7());
    sqlx::query("INSERT INTO users (id, email, password_hash, role) VALUES ($1, 'a@example.invalid', 'x', 'member')")
        .bind(user)
        .execute(pool)
        .await?;
    sqlx::query("INSERT INTO workspaces (id, owner_id, name) VALUES ($1, $2, 'w')")
        .bind(workspace)
        .bind(user)
        .execute(pool)
        .await?;
    for task in [lead_task, member] {
        sqlx::query(
            "INSERT INTO conversations (id, owner_id, title, model_route, backend, template, workspace_id) \
             VALUES ($1, $2, 'task', 'local', 'docker', 'workstation', $3)",
        )
        .bind(task)
        .bind(user)
        .bind(workspace)
        .execute(pool)
        .await?;
    }
    sqlx::query("INSERT INTO channels (id, owner_id, name, rule) VALUES ($1, $2, 'team', 'human')")
        .bind(channel)
        .bind(user)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO agent_teams (id, channel_id, lead_conversation, owner_id, token_budget, deadline_at) \
         VALUES ($1, $2, $3, $4, 1000, now() + interval '1 hour')",
    )
    .bind(team)
    .bind(channel)
    .bind(lead_task)
    .bind(user)
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO agent_team_members (conversation_id, team_id, name, role, workspace, state) \
         VALUES ($1, $2, 'scout', 'scout', 'my_files', 'working')",
    )
    .bind(member)
    .bind(team)
    .execute(pool)
    .await?;
    turn(
        pool,
        (user, member),
        &format!("team-start:{member}"),
        status,
    )
    .await?;
    Ok(member)
}

/// A turn of `member`'s under `key`, stored as `status`.
async fn turn(
    pool: &PgPool,
    (user, member): (Uuid, Uuid),
    key: &str,
    status: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO idempotency (key, user_id, route, response_status, response_body, conversation_id, body_hash, \
         queued_frame, execution_status, execution_error) VALUES ($1, $2, 'messages', 202, convert_to('{}', 'UTF8'), $3, \
         sha256(''), convert_to('{}', 'UTF8'), $4, CASE WHEN $4 = 'failed' THEN 'sandbox_failed' END)",
    )
    .bind(key)
    .bind(user)
    .bind(member)
    .bind(status)
    .execute(pool)
    .await?;
    Ok(())
}

/// The member's state and its count of failures, and how often its lead was told.
pub(crate) async fn told(pool: &PgPool, member: Uuid) -> Result<(String, i32, i64), sqlx::Error> {
    sqlx::query_as(
        "SELECT m.state, m.failures, (SELECT count(*) FROM channel_messages n JOIN agent_teams t \
         ON t.channel_id = n.channel_id WHERE t.id = m.team_id AND n.type = 'notice') \
         FROM agent_team_members m WHERE m.conversation_id = $1",
    )
    .bind(member)
    .fetch_one(pool)
    .await
}

// TEST: GW-I-850
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_850_a_start_that_failed_is_told_once_by_the_start_then_the_sweep(
    pool: PgPool,
) -> TestResult {
    let member = member(&pool, "failed").await?;
    dropped(&pool, member, By::Start).await?;
    dropped(&pool, member, By::Later).await?;
    assert_eq!(told(&pool, member).await?, ("failed".to_owned(), 1, 1));
    Ok(())
}

// TEST: GW-I-850
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_850_a_start_that_failed_is_told_once_by_the_sweep_then_the_start(
    pool: PgPool,
) -> TestResult {
    let member = member(&pool, "failed").await?;
    dropped(&pool, member, By::Later).await?;
    dropped(&pool, member, By::Start).await?;
    assert_eq!(told(&pool, member).await?, ("failed".to_owned(), 1, 1));
    // Its brief sent again and dropped again, while it still reads as failed, or waits after a run without it: each is
    // another start.
    let user = sqlx::query_scalar("SELECT owner_id FROM conversations WHERE id = $1")
        .bind(member)
        .fetch_one(&pool)
        .await?;
    let key = format!("team-start:{member}:again-1");
    turn(&pool, (user, member), &key, "failed").await?;
    dropped(&pool, member, By::Later).await?;
    assert_eq!(told(&pool, member).await?.2, 1, "the start itself tells it");
    dropped(&pool, member, By::Start).await?;
    assert_eq!(told(&pool, member).await?, ("failed".to_owned(), 2, 2));
    sqlx::query("UPDATE agent_team_members SET state = 'waiting', failed_run = false WHERE conversation_id = $1")
        .bind(member)
        .execute(&pool)
        .await?;
    let key = format!("team-start:{member}:again-2");
    turn(&pool, (user, member), &key, "failed").await?;
    dropped(&pool, member, By::Start).await?;
    assert_eq!(told(&pool, member).await?, ("failed".to_owned(), 3, 3));
    Ok(())
}

// TEST: GW-I-850
/// A sweep that began before the start failed, and saw the failure only once it had the member's row, must not leave a notice
/// older than that failure: the start would tell it again.
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_850_a_sweep_that_began_before_the_failure_tells_it_once(pool: PgPool) -> TestResult {
    let member = member(&pool, "failed").await?;
    // The failure's time lies after the sweep's beginning.
    sqlx::query("UPDATE idempotency SET updated_at = clock_timestamp() + interval '300 milliseconds' WHERE conversation_id = $1")
        .bind(member)
        .execute(&pool)
        .await?;
    dropped(&pool, member, By::Later).await?;
    dropped(&pool, member, By::Start).await?;
    assert_eq!(told(&pool, member).await?, ("failed".to_owned(), 1, 1));
    Ok(())
}
