//! Stores that a task's queued messages failed. Whatever the database thinks of the reason, they do fail: one left as queued
//! would wait for ever (GW-I-654).
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::GatewayError;

/// The database's code for a value a check constraint refuses.
const CHECK_VIOLATION: &str = "23514";

/// Which of a task's queued actions fail.
#[derive(Clone, Copy)]
pub(super) enum Which<'a> {
    All,
    /// The one with this key, of this person.
    One(&'a str, Uuid),
}

/// An action that failed here.
pub(super) struct Failed {
    pub key: String,
    pub user_id: Uuid,
    pub route: String,
    pub queued_frame: Option<Vec<u8>>,
}

/// Marks them failed with `code` and `cause` and returns them. A database that refuses the cause gets the code alone,
/// and one that refuses that too the code every version has.
pub(super) async fn store(
    pool: &PgPool,
    task: Uuid,
    which: Which<'_>,
    code: &str,
    cause: Option<&str>,
) -> Result<Vec<Failed>, GatewayError> {
    let plain = tqa_types::ErrorCode::SandboxFailed.as_str();
    for (code, cause) in [(code, cause), (code, None)] {
        match write(pool, task, which, code, cause).await {
            Err(error) if refused(&error) => {
                tracing::error!(conversation_id = %task, code, cause,
                    "the database refused why a message failed; storing the failure with less");
            }
            written => return Ok(briefs(pool, task, written?).await),
        }
    }
    let failed = write(pool, task, which, plain, None).await?;
    Ok(briefs(pool, task, failed).await)
}

/// Among them a watcher's, which goes again once an environment starts ([`crate::actions::started_again`]), and a helper's
/// turn with its brief: it fails with it, and its lead is told (GW-I-840). What can't be stored now is finished by the
/// members' sweep.
async fn briefs(pool: &PgPool, task: Uuid, failed: Vec<Failed>) -> Vec<Failed> {
    use crate::{actions::started_again, teams::first_turn};
    for row in &failed {
        started_again::dropped(&row.key);
    }
    if failed.iter().any(|row| first_turn::holds_brief(&row.key))
        // Boxed: it would otherwise enlarge every future that can fail an action (clippy::large_futures).
        && let Err(error) = Box::pin(first_turn::dropped(pool, task, first_turn::By::Start)).await
    {
        tracing::warn!(conversation_id = %task, code = error.code(),
            "a helper's lead wasn't told yet that its environment didn't start; the next sweep tells it");
    }
    failed
}

async fn write(
    pool: &PgPool,
    task: Uuid,
    which: Which<'_>,
    code: &str,
    cause: Option<&str>,
) -> Result<Vec<Failed>, sqlx::Error> {
    let (key, person) = match which {
        Which::All => (None, None),
        Which::One(key, person) => (Some(key), Some(person)),
    };
    sqlx::query_as!(
        Failed,
        "UPDATE idempotency SET execution_status='failed',execution_error=$2,execution_cause=$3,updated_at=CURRENT_TIMESTAMP \
         WHERE conversation_id=$1 AND execution_status='queued' \
         AND ($4::text IS NULL OR (key=$4 AND user_id=$5::uuid)) RETURNING key,user_id,route,queued_frame",
        task,
        code,
        cause,
        key,
        person
    )
    .fetch_all(pool)
    .await
}

fn refused(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|code| code == CHECK_VIOLATION)
}

#[cfg(test)]
mod tests {
    use super::{Which, store};
    use crate::teams::first_turn::tests::{member, told};

    // TEST: GW-I-840
    /// The failed start itself tells the lead: no sweep runs here that could do it later.
    #[sqlx::test]
    #[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
    async fn gw_i_840_the_failed_start_itself_tells_the_lead(
        pool: sqlx::PgPool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let member = member(&pool, "queued").await?;
        let failed = store(&pool, member, Which::All, "sandbox_failed", None).await?;
        assert_eq!(failed.len(), 1);
        assert_eq!(told(&pool, member).await?, ("failed".to_owned(), 1, 1));
        Ok(())
    }
}
