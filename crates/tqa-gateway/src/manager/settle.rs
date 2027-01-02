//! What becomes of the messages and Stops a sandbox had been handed, or half handed, when it is gone (GW-I-558,
//! GW-I-559). Settled once, in the transaction that removes the sandbox's record: its token is revoked and its removal
//! confirmed by then, so nothing is left that could still take one, and its journal says all it did.
//!
//! A message its runtime had taken is in the journal, and the next runtime starts its run from there: sent again, it
//! would be answered twice. Known limit: that the task waits for one is kept in the line, in memory, so a restart in
//! between leaves such a message until its person writes again.
//!
//! A message is put back once: when its next sandbox goes too without having taken it, it fails and its person is told,
//! or a runtime broken in just that way would cost a sandbox for ever. Which were put back is known in memory only, so a
//! restart gives one more try.
use super::{Teardown, access::Turn};
use crate::{GatewayError, storage::Storage};
use sqlx::PgConnection;
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};
use time::OffsetDateTime;
use uuid::Uuid;

/// The messages put back when a task's last sandbox ended, by task. Each settling of a task replaces what it held, so it
/// holds no more than the tasks whose last sandbox left one.
#[derive(Default)]
pub(super) struct PutBack(Mutex<HashMap<Uuid, Vec<Turn>>>);

impl PutBack {
    /// What was put back at `task`'s last settling.
    pub(super) fn of(&self, task: Uuid) -> Vec<Turn> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.get(&task).cloned().unwrap_or_default()
    }

    /// `turns` were put back at `task`'s settling; none forgets the task.
    pub(super) fn now(&self, task: Uuid, turns: Vec<Turn>) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if turns.is_empty() {
            held.remove(&task);
        } else {
            held.insert(task, turns);
        }
    }
}

/// Whether the task's work goes on after a sandbox ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Ending {
    /// The next sandbox goes on with it.
    GoesOn,
    /// Nothing replaces the sandbox until its person asks again: it would only end the next one too.
    Fails,
    /// The work ended with it, by whoever ended the task, its access or its team, who also settled its messages.
    Over,
}

impl Teardown {
    /// Every reason is named, so a new one has to say what becomes of the work.
    pub(super) const fn ending(self) -> Ending {
        match self {
            Self::Idle
            | Self::Lifetime
            | Self::LifetimeBusy
            | Self::Eviction
            | Self::HandOver
            | Self::EnvironmentSwitch
            | Self::RuntimeUpdate
            | Self::Administrator
            | Self::StartFailed
            | Self::Unconfirmed
            | Self::Lost => Ending::GoesOn,
            // A retry knows only that something failed before it: the slot keeps the first reason. Without one, a
            // failure that is seen is better than a loop that isn't.
            Self::RepeatedLoss | Self::Refused | Self::Quota | Self::Reconcile | Self::Retry => {
                Ending::Fails
            }
            Self::TaskDeleted
            | Self::WorkspaceDeleted
            | Self::WorkspaceAccess
            | Self::PersonOff
            | Self::TeamStopped
            | Self::Stray => Ending::Over,
        }
    }
}

/// What the caller still has to do.
#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct Settled {
    /// A message is in the journal and unanswered: the task needs a sandbox, though nothing is queued.
    pub unanswered: bool,
    /// What the page lists of the task's messages changed: one waits again, wasn't sent, or was stopped.
    pub changed: bool,
    /// The routes of messages that failed for want of a second try: nobody else says why.
    pub given_up: Vec<String>,
    /// The messages put back.
    pub put_back: Vec<Turn>,
    /// Other tasks' messages that failed here, whose senders are to be told after the commit.
    pub untold: Vec<crate::task_messages::Undelivered>,
}

/// Settles what `task`'s removed sandbox left unfinished. The caller holds the task's row, so the journal is whole.
///
/// # Errors
/// Storage failure.
pub(super) async fn settle(
    connection: &mut PgConnection,
    storage: &Storage,
    task: Uuid,
    ending: Ending,
    before: &[Turn],
) -> Result<Settled, GatewayError> {
    // In flight as `lease::turn_in_flight` has it, without its bound: nobody takes them any more. "Taken" is the
    // runtime's own rule for a resume (`tqa_context`): a user message after the last run's start; asked for each
    // message, as an older one that was never answered says nothing about a newer one.
    let left = sqlx::query!(
        "SELECT i.key, i.user_id, i.ordinal, i.route, i.created_at, i.queued_frame, \
         i.route LIKE '%/messages' AS \"message!\" \
         FROM idempotency i LEFT JOIN LATERAL (SELECT e.lifecycle, e.created_at FROM events e \
         WHERE e.conversation_id=$1 AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1) latest ON true \
         WHERE i.conversation_id=$1 AND i.team_copy_seq IS NULL AND ((i.route LIKE '%/messages' \
         AND (i.execution_status='sending' OR (i.execution_status='delivered' \
         AND i.updated_at>COALESCE(latest.created_at,'-infinity'::timestamptz) \
         AND COALESCE(latest.lifecycle,'') NOT IN ('run.started','run.resumed')))) \
         OR (i.route LIKE '%/cancel' AND i.execution_status IN ('queued','sending'))) \
         ORDER BY i.ordinal FOR UPDATE OF i",
        task
    )
    .fetch_all(&mut *connection)
    .await?;
    if left.is_empty() || ending == Ending::Over && left.iter().all(|row| row.message) {
        return Ok(Settled::default());
    }
    let journaled = if left.iter().any(|row| row.message) {
        crate::events::unanswered(&mut *connection, storage, task).await?
    } else {
        Vec::new()
    };
    let is_taken = |sent: OffsetDateTime| journaled.iter().any(|message| message.at >= sent);
    let last_stop = left
        .iter()
        .rev()
        .find(|row| !row.message)
        .map(|row| row.ordinal);
    let unanswered = left
        .iter()
        .any(|row| row.message && is_taken(row.created_at));
    let (mut again, mut taken, mut failed, mut ended) = (vec![], vec![], vec![], vec![]);
    // A Stop with nothing to stop is dropped: no sandbox starts only to be told.
    let stops = ending == Ending::GoesOn && (unanswered || run_is_open(connection, task).await?);
    let (mut given_up, mut put_back, mut untold) = (vec![], vec![], vec![]);
    for row in left {
        let frame = row.queued_frame.as_deref();
        let message = super::unsent::not_started(task, (&row.key, row.user_id), frame)?;
        let turn: Turn = (row.key, row.user_id);
        match (row.message, ending) {
            (true, Ending::Over) => {}
            // In the transcript, and answered by the next runtime, whenever its person has one again: told as not sent, with
            // Send again beside it, it would be answered twice.
            (true, _) if is_taken(row.created_at) => taken.push(turn),
            // Failed, another task's message never goes later: its sender is told.
            (true, Ending::Fails) => {
                failed.push(turn);
                untold.extend(message);
            }
            // Its person stopped it before anyone took it: their own words, never a watcher's or another task's.
            (true, Ending::GoesOn)
                if last_stop.is_some_and(|stop| stop > row.ordinal)
                    && super::unsent::typed(frame) =>
            {
                ended.push(turn);
            }
            (true, Ending::GoesOn) if before.contains(&turn) => {
                given_up.push(row.route);
                failed.push(turn);
                untold.extend(message);
            }
            (true, Ending::GoesOn) => {
                put_back.push(turn.clone());
                again.push(turn);
            }
            (false, _) if stops => again.push(turn),
            (false, _) => ended.push(turn),
        }
    }
    let settled = Settled {
        unanswered: unanswered && ending == Ending::GoesOn,
        changed: !(again.is_empty() && failed.is_empty() && ended.is_empty()),
        given_up,
        put_back,
        untold,
    };
    set(connection, again, "queued", None).await?;
    set(connection, taken, "delivered", None).await?;
    let cause = tqa_types::ErrorCode::SandboxFailed.as_str();
    set(connection, failed, "failed", Some(cause)).await?;
    super::access::end_turns(connection, ended).await?;
    Ok(settled)
}

async fn run_is_open(connection: &mut PgConnection, task: Uuid) -> Result<bool, GatewayError> {
    let activity = crate::events::run_activity(connection, task).await?;
    Ok(activity.unfinished())
}

/// `turns` are `status` now; one that waits again is held, as any the runtime gave back.
async fn set(
    connection: &mut PgConnection,
    turns: Vec<Turn>,
    status: &str,
    error: Option<&str>,
) -> Result<(), GatewayError> {
    if turns.is_empty() {
        return Ok(());
    }
    let (keys, users): (Vec<String>, Vec<Uuid>) = turns.into_iter().unzip();
    sqlx::query!(
        "UPDATE idempotency SET execution_status=$3, execution_error=$4, \
         held=(held OR ($3='queued' AND route LIKE '%/messages')), updated_at=CURRENT_TIMESTAMP \
         WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))",
        &keys,
        &users,
        status,
        error
    )
    .execute(connection)
    .await?;
    Ok(())
}
