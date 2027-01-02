//! When a task whose run failed is woken again (GW-I-618 to GW-I-623): at the next look, then after a minute, five, and
//! every fifteen minutes from then on, counted over the failures in a row. A team's lead, a helper and a channel's
//! agent have messages the gateway wakes them for until they are read; a run that fails before reading leaves them
//! unread, so without a pause each look woke it into the next failure. A message that came after the last failed run
//! STARTED wakes it at once, since it wasn't in that run, which may have hung for minutes before it failed: one more
//! run, never a loop. So does another model or a repaired one: the failures before that change no longer count. Nor do
//! failed runs that the person left out as they went back (GW-I-753); a run that ended otherwise ends the row of failures,
//! left out or not.
//!
//! The failures are read from the stored runs, so a restart of the gateway changes nothing. Only the mark of a changed
//! model is kept in memory; without it a task waits its pause out, at most fifteen minutes.
use crate::{GatewayError, app::State};
use sqlx::PgConnection;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// The pause after the first failure in a row, the second, the third, and every one after it, in seconds. After the
/// first there is none beyond the next look (15 s for a team, 5 s for a channel), so a short outage heals as it did.
const PAUSES: [f64; 4] = [0.0, 60.0, 300.0, 900.0];
/// Past this many marked tasks the marks go: a task then waits its pause out.
const MARKED: usize = 10_000;

/// Each task whose model was changed or repaired after a failure or during a run: where its failures count from.
static CHANGED: LazyLock<Mutex<HashMap<Uuid, i64>>> = LazyLock::new(Mutex::default);

/// What may wake the task before its pause is over: a message to it that it hasn't read.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Unread {
    /// In its team's log, after `after`; to a lead, or to the helper itself.
    Team {
        channel: Uuid,
        after: i64,
        lead: bool,
    },
    /// In a channel it is a member of, after `after`.
    Channel { channel: Uuid, after: i64 },
}

/// The pause after `in_a_row` failures, in seconds.
fn pause(in_a_row: usize) -> f64 {
    in_a_row
        .checked_sub(1)
        .map_or(0.0, |failure| *PAUSES.get(failure).unwrap_or(&900.0))
}

/// Whether the pause after `in_a_row` failures is over, `age` seconds after the last one.
fn over(in_a_row: usize, age: f64) -> bool {
    age >= pause(in_a_row)
}

/// Whether `task`'s next wake waits: its last runs failed, the pause after them isn't over, and no message came since
/// the last of them started.
///
/// # Errors
/// Storage failure.
pub(crate) async fn waits(
    connection: &mut PgConnection,
    task: Uuid,
    unread: Unread,
) -> Result<bool, GatewayError> {
    Ok(until(connection, task, unread).await?.is_some())
}

/// Until when `task`'s next wake waits, as [`waits`]; none when it goes at the next look.
async fn until(
    connection: &mut PgConnection,
    task: Uuid,
    unread: Unread,
) -> Result<Option<OffsetDateTime>, GatewayError> {
    let ends = sqlx::query!(
        "SELECT seq, run_id, lifecycle AS \"lifecycle!\", created_at, \
         EXTRACT(EPOCH FROM clock_timestamp() - created_at)::double precision AS \"age!\" FROM events e \
         WHERE conversation_id = $1 AND lifecycle IN ('run.completed', 'run.failed', 'run.cancelled') \
         AND NOT (lifecycle = 'run.failed' AND EXISTS (SELECT 1 FROM conversations c, \
            jsonb_array_elements(COALESCE(c.left_out, '[]'::jsonb)) AS part \
            WHERE c.id = $1 AND e.seq BETWEEN (part->>'from')::bigint AND (part->>'through')::bigint)) \
         ORDER BY seq DESC LIMIT 4",
        task
    )
    .fetch_all(&mut *connection)
    .await?;
    let from = {
        let mut changed = CHANGED.lock().unwrap_or_else(PoisonError::into_inner);
        if ends.first().is_none_or(|end| end.lifecycle != "run.failed") {
            changed.remove(&task);
        }
        changed.get(&task).copied().unwrap_or(0)
    };
    let failed: Vec<_> = ends
        .iter()
        .take_while(|end| end.lifecycle == "run.failed" && end.seq > from)
        .collect();
    let Some(last) = failed.first() else {
        return Ok(None);
    };
    if over(failed.len(), last.age) {
        return Ok(None);
    }
    // A run that failed before its start was stored counts from its end.
    let since = sqlx::query_scalar!(
        "SELECT created_at FROM events WHERE conversation_id = $1 AND run_id = $2 AND lifecycle = 'run.started' \
         ORDER BY seq DESC LIMIT 1",
        task,
        last.run_id
    )
    .fetch_optional(&mut *connection)
    .await?
    .unwrap_or(last.created_at);
    let newer = newer(connection, task, unread, since).await?;
    Ok((!newer).then(|| last.created_at + Duration::seconds_f64(pause(failed.len()))))
}

/// Whether a message of `unread` came after `since`.
///
/// # Errors
/// Storage failure.
pub(crate) async fn newer(
    connection: &mut PgConnection,
    task: Uuid,
    unread: Unread,
    since: OffsetDateTime,
) -> Result<bool, GatewayError> {
    Ok(match unread {
        Unread::Team {
            channel,
            after,
            lead,
        } => {
            sqlx::query_scalar!(
                "SELECT EXISTS (SELECT 1 FROM channel_messages WHERE channel_id = $1 AND seq > $2 AND created_at > $3 \
                 AND (to_kind = 'team' OR ($4 AND to_kind = 'lead') \
                      OR (NOT $4 AND (to_kind = 'members' OR to_conversation = $5)))) AS \"newer!\"",
                channel,
                after,
                since,
                lead,
                task
            )
            .fetch_one(connection)
            .await?
        }
        Unread::Channel { channel, after } => {
            sqlx::query_scalar!(
                "SELECT EXISTS (SELECT 1 FROM channel_messages WHERE channel_id = $1 AND seq > $2 AND created_at > $3 \
                 AND $4 = ANY(wakes)) AS \"newer!\"",
                channel,
                after,
                since,
                task
            )
            .fetch_one(connection)
            .await?
        }
    })
}

/// The keys of the wakes that `task` is due now, as a team's and a channel's pass would send them: for its page, which says when
/// one that went with a failed start is tried again.
///
/// # Errors
/// Storage failure.
pub(crate) async fn wakes(state: &State, task: Uuid) -> Result<Vec<String>, GatewayError> {
    let mut keys = crate::teams::wake::keys(state, task).await?;
    keys.extend(crate::channels::wake::next::keys(state, task).await?);
    Ok(keys)
}

/// When the gateway wakes `task` again by itself, for its page (GW-I-635): the same rule as each wake's. None when its
/// last run didn't fail, when a turn waits for it already, when nobody wakes it, and when it goes at the next look.
///
/// # Errors
/// Storage failure.
pub(crate) async fn next_try(
    state: &State,
    task: Uuid,
) -> Result<Option<OffsetDateTime>, GatewayError> {
    let rests = sqlx::query_scalar!(
        "SELECT COALESCE((SELECT lifecycle IN ('run.completed', 'run.failed', 'run.cancelled') FROM events \
                          WHERE conversation_id = $1 AND lifecycle IS NOT NULL ORDER BY seq DESC LIMIT 1), false) \
         AND COALESCE((SELECT lifecycle = 'run.failed' FROM events e WHERE conversation_id = $1 \
                          AND lifecycle IN ('run.completed', 'run.failed', 'run.cancelled') \
                          AND NOT (lifecycle = 'run.failed' AND EXISTS (SELECT 1 FROM conversations c, \
                             jsonb_array_elements(COALESCE(c.left_out, '[]'::jsonb)) AS part WHERE c.id = $1 \
                             AND e.seq BETWEEN (part->>'from')::bigint AND (part->>'through')::bigint)) \
                          ORDER BY seq DESC LIMIT 1), false) \
         AND NOT EXISTS (SELECT 1 FROM idempotency WHERE conversation_id = $1 AND execution_status = 'queued') \
         AS \"rests!\"",
        task
    )
    .fetch_one(&state.pool)
    .await?;
    if !rests {
        return Ok(None);
    }
    let mut unread = crate::teams::wake::unread(state, task).await?;
    unread.extend(crate::channels::wake::next::unread(state, task).await?);
    let mut next: Option<OffsetDateTime> = None;
    let mut connection = state.pool.acquire().await?;
    for one in unread {
        let Some(at) = until(&mut connection, task, one).await? else {
            return Ok(None);
        };
        next = Some(next.map_or(at, |earlier| earlier.min(at)));
    }
    Ok(next)
}

/// The model of `task` was changed: what waits for it wakes it at once.
pub(crate) async fn model_changed(state: &State, task: Uuid) {
    mark(state, &[task], &[]).await;
}

/// The model routes `routes` were changed: what waits for their tasks wakes them at once.
pub(crate) async fn routes_changed(state: &State, routes: &[String]) {
    mark(state, &[], routes).await;
}

/// The shared key `reference` has another value: so do the routes that send it.
pub(crate) async fn key_changed(state: &State, reference: &str) {
    let settings = state.settings.current();
    let routes: Vec<String> = settings
        .registry
        .names()
        .filter(|name| {
            settings
                .registry
                .get(name)
                .is_some_and(|route| route.key_ref.as_deref() == Some(reference))
        })
        .map(str::to_owned)
        .collect();
    if !routes.is_empty() {
        routes_changed(state, &routes).await;
    }
}

/// Marks the tasks whose last run failed, or still goes and may fail for the old model's fault. Never fails the change
/// it follows, since a task without its mark only waits its pause out.
async fn mark(state: &State, tasks: &[Uuid], routes: &[String]) {
    let failing = crate::io::bounded(state.config.io_timeout(), &state.cancel, async {
        Ok(sqlx::query!(
            "SELECT c.id, e.seq AS \"seq!\" FROM conversations c JOIN LATERAL (SELECT seq, lifecycle FROM events \
             WHERE conversation_id = c.id AND lifecycle IS NOT NULL ORDER BY seq DESC LIMIT 1) e ON true \
             WHERE c.state = 'active' AND (c.id = ANY($1) OR c.model_route = ANY($2)) \
             AND e.lifecycle IN ('run.failed', 'run.started', 'run.resumed')",
            tasks,
            routes
        )
        .fetch_all(&state.pool)
        .await?)
    })
    .await;
    match failing {
        Ok(failing) => {
            let mut changed = CHANGED.lock().unwrap_or_else(PoisonError::into_inner);
            if changed.len() + failing.len() > MARKED {
                changed.clear();
            }
            changed.extend(failing.into_iter().map(|task| (task.id, task.seq)));
        }
        Err(error) => {
            tracing::info!(
                code = error.code(),
                "a changed model's failing tasks weren't marked: they are woken again after their pause"
            );
            return;
        }
    }
    // The teams' next look is now; the channels' sweep comes within five seconds.
    state.reconciler.wake();
}

#[cfg(test)]
#[path = "woken_again_tests.rs"]
mod tests;
