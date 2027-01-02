//! A task whose person may no longer run it (`workspaces::may_run`; GW-I-461, GW-I-444): its turns are withdrawn for
//! good, its sandbox ends with its run, and nothing replaces it, so nothing old goes on when the person may run it again.
use super::{SandboxManager, Slot, Teardown};
use crate::{
    GatewayError,
    channels::wake,
    workspaces::may_run::{self, MayNot},
};
use sqlx::PgConnection;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tqa_types::{ConversationId, EndCause, SandboxState};
use uuid::Uuid;

/// A stored turn: its key and the user it is stored under.
pub(super) type Turn = (String, Uuid);

/// How often a stop looks whether the task's worker is done.
const WORKER_POLL: Duration = Duration::from_millis(100);

const fn teardown(why: MayNot) -> Teardown {
    match why {
        MayNot::PersonOff => Teardown::PersonOff,
        MayNot::WorkspaceEdit => Teardown::WorkspaceAccess,
    }
}

/// What the run's end says of it.
const fn end_cause(why: MayNot) -> EndCause {
    match why {
        MayNot::PersonOff => EndCause::AccountOff,
        MayNot::WorkspaceEdit => EndCause::WorkspaceAccess,
    }
}

/// Ends `turns`, whose rows the caller holds. A channel's wake is deleted, as `withdraw_wake` does: kept as cancelled
/// it would count as on its way, and its key, the same until the agent reads, would silence the next post's wake.
pub(super) async fn end_turns(
    connection: &mut PgConnection,
    turns: Vec<Turn>,
) -> Result<(), GatewayError> {
    let (wakes, others): (Vec<Turn>, Vec<Turn>) = turns
        .into_iter()
        .partition(|(key, _)| key.starts_with(crate::channels::wake::KEY));
    let (keys, users): (Vec<String>, Vec<Uuid>) = wakes.into_iter().unzip();
    if !keys.is_empty() {
        sqlx::query!(
            "DELETE FROM idempotency WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))",
            &keys,
            &users
        )
        .execute(&mut *connection)
        .await?;
    }
    let (keys, users): (Vec<String>, Vec<Uuid>) = others.into_iter().unzip();
    if !keys.is_empty() {
        sqlx::query!(
            "UPDATE idempotency SET execution_status='cancelled',execution_error=NULL,updated_at=CURRENT_TIMESTAMP \
             WHERE (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))",
            &keys,
            &users
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// Takes everything that `tasks` could still act with, in the transaction that takes their person's right away: their
/// sandboxes' tokens and host-key grants, and every turn not yet a run's, also one being sent, or delivered and taken by
/// no run, which a busy or silent runtime gives back later, or waiting for room (GW-I-691) or for an environment (GW-I-860).
/// After the commit: [`SandboxManager::access_ended`].
///
/// It waits for the turns' rows, in one fixed order, and locks no task's row: a message holds its task's and then
/// waits for the person's and the share's.
///
/// # Errors
/// Storage failure.
pub(crate) async fn end_access(
    connection: &mut PgConnection,
    tasks: &[Uuid],
) -> Result<(), GatewayError> {
    if tasks.is_empty() {
        return Ok(());
    }
    sqlx::query!(
        "DELETE FROM runtime_tokens WHERE conversation_id=ANY($1)",
        tasks
    )
    .execute(&mut *connection)
    .await?;
    crate::host_keys::end_tasks(&mut *connection, tasks).await?;
    let turns = sqlx::query!(
        "SELECT i.key,i.user_id,(i.execution_status='failed' AND i.execution_error IS NOT NULL) AS \"dropped!\" \
         FROM idempotency i LEFT JOIN LATERAL (SELECT e.created_at FROM events e \
         WHERE e.conversation_id=i.conversation_id AND e.lifecycle IS NOT NULL ORDER BY e.seq DESC LIMIT 1) latest ON true \
         WHERE i.conversation_id=ANY($1) AND (i.execution_status IN ('queued','waiting','sending') \
         OR (i.execution_status='failed' AND (i.execution_error IS NULL AND i.held OR i.execution_error=ANY($2))) \
         OR (i.execution_status='delivered' \
         AND i.route='/api/v1/conversations/'||i.conversation_id||'/messages' AND i.team_copy_seq IS NULL \
         AND i.updated_at>COALESCE(latest.created_at,'-infinity'::timestamptz))) \
         ORDER BY i.conversation_id,i.ordinal FOR UPDATE OF i",
        tasks,
        &crate::actions::held::START_FAILED.map(str::to_owned)
    )
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    // Dropped with a start: taken here in their order too, and given up below.
    .filter(|row| !row.dropped)
    .map(|row| (row.key, row.user_id))
    .collect();
    end_turns(connection, turns).await?;
    crate::actions::started_again::give_up(connection, tasks).await?;
    crate::channels::wake::forget(connection, tasks).await
}

/// [`end_access`] for every task of `person`, in the transaction that switches them off, which holds their row: a
/// message being sent holds it too, so its turn is stored by now, and a later one is refused. Answers the tasks with
/// something to stop, for [`SandboxManager::access_ended`]: a person may have thousands that only lie there.
///
/// Ask it after the person's agent teams are told to stop: a lead's read holds its team's row and then wants its turns'.
///
/// # Errors
/// Storage failure.
pub(crate) async fn end_person(
    connection: &mut PgConnection,
    person: Uuid,
) -> Result<Vec<Uuid>, GatewayError> {
    let rows = sqlx::query!(
        "SELECT c.id,(EXISTS(SELECT 1 FROM sandbox_instances s WHERE s.conversation_id=c.id) \
         OR EXISTS(SELECT 1 FROM idempotency i WHERE i.conversation_id=c.id AND i.execution_status IN ('queued','waiting','sending')) \
         OR COALESCE((SELECT e.lifecycle FROM events e WHERE e.conversation_id=c.id AND e.lifecycle IS NOT NULL \
         ORDER BY e.seq DESC LIMIT 1) IN ('run.started','run.resumed'),false)) AS \"busy!\" \
         FROM conversations c WHERE c.owner_id=$1 AND c.state='active' ORDER BY c.id",
        person
    )
    .fetch_all(&mut *connection)
    .await?;
    let tasks: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    end_access(connection, &tasks).await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| row.busy.then_some(row.id))
        .collect())
}

impl SandboxManager {
    /// After the commit of [`end_access`]: each task's sandbox ends, with its run, and its open pages hear that nothing
    /// waits any more. In the background: the answer to whoever took the right away doesn't wait for it, and the
    /// worker's own pass finds what this misses.
    pub(crate) fn access_ended(self: &Arc<Self>, tasks: Vec<Uuid>, why: MayNot) {
        let manager = self.clone();
        self.services.tasks.spawn(async move {
            // All are told first, then each is seen to its end.
            let mut stopping = Vec::new();
            for task in tasks {
                match manager.stop_ended(task, why).await {
                    Ok(told) => stopping.push(told),
                    Err(error) => tracing::warn!(conversation_id = %task, code = error.code(),
                        "a task whose person lost it is left to its worker's own pass"),
                }
            }
            // Side by side: a teardown that hangs holds back its own task's end only.
            futures::future::join_all(
                stopping
                    .iter()
                    .map(|(id, slot)| manager.end_unworked(id, slot.as_ref(), why)),
            )
            .await;
        });
    }

    async fn stop_ended(
        &self,
        task: Uuid,
        why: MayNot,
    ) -> Result<(ConversationId, Option<Arc<Slot>>), GatewayError> {
        let id = conversation_id(task)?;
        // A held screen's hand-back is told why before anything goes: with the link gone the screen's relay reads the
        // sandbox as ended, and the worker's retirement comes later (ADR-0039 section 6, GW-I-500).
        crate::screen::teardown_begun(&id, teardown(why));
        // Its token is gone, so it can't dial again; the link itself would live until the sandbox is removed.
        self.services.links.remove(&id)?;
        let slot = self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(&id)
            .filter(|slot| slot.running.load(Ordering::Acquire))
            .cloned();
        if slot.is_some() {
            self.retire_for_switch(&id, teardown(why))?;
        }
        self.notify_queue(&id, None).await;
        self.withdrawn(&id).await?;
        Ok((id, slot))
    }

    /// Ends the run that no worker is there to end: its sandbox had reached its lifetime, or was lost, and the run
    /// waited for a place. With a worker (`slot`), that one ends it; one that stopped without seeing the request (it
    /// found no place just then) leaves it to this too.
    async fn end_unworked(&self, id: &ConversationId, slot: Option<&Arc<Slot>>, why: MayNot) {
        if let Some(slot) = slot {
            while slot.running.load(Ordering::Acquire) {
                tokio::select! {
                    () = tokio::time::sleep(WORKER_POLL) => {}
                    () = self.services.cancel.cancelled() => return,
                }
            }
            if slot.take_ask().is_none() {
                return;
            }
        }
        if let Err(error) = self
            .services
            .events
            .end_run_for(id, Some(end_cause(why)))
            .await
        {
            tracing::warn!(conversation_id = %id, code = error.code(), "the end of a run whose task may not run wasn't recorded; the next start of the gateway does it");
        }
    }

    /// Refuses unless `id` may run now.
    pub(super) async fn refuse_unless_may_run(
        &self,
        id: &ConversationId,
    ) -> Result<(), GatewayError> {
        match self.may_not_run(id).await? {
            Some(why) => Err(why.refusal()),
            None => Ok(()),
        }
    }

    /// The worker's `outcome`, unless its task may not run: then that is why it stopped, whatever failed on the way (a
    /// runtime whose token went while it started), and the task ends quietly instead of as a failure.
    pub(super) async fn refused_or(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        outcome: Result<(), GatewayError>,
    ) -> Result<(), GatewayError> {
        let Err(error) = outcome else {
            return Ok(());
        };
        if matches!(error, GatewayError::Busy | GatewayError::Cancelled) {
            return Err(error);
        }
        // The rule itself, never a guess from the error: an allowed person's run must not read as stopped.
        match self.may_not_run(id).await {
            Ok(Some(why)) => self.end_refused(id, slot, teardown(why)).await,
            Ok(None) | Err(_) => Err(error),
        }
    }

    async fn may_not_run(&self, id: &ConversationId) -> Result<Option<MayNot>, GatewayError> {
        let task = crate::conversations::uuid(id)?;
        self.bounded(async {
            let mut connection = self.services.pool.acquire().await?;
            may_run::why_not(&mut connection, task).await
        })
        .await
    }

    /// Ends the sandbox and its run for good: the turns that wait are withdrawn, the history gets the run's end, and
    /// nothing replaces it.
    pub(super) async fn end_refused(
        self: &Arc<Self>,
        id: &ConversationId,
        slot: &Arc<Slot>,
        why: Teardown,
    ) -> Result<(), GatewayError> {
        let cause = match why {
            Teardown::PersonOff => Some(EndCause::AccountOff),
            Teardown::WorkspaceAccess => Some(EndCause::WorkspaceAccess),
            _ => None,
        };
        self.mark_closing(id).await?;
        let retired = self.retire(id, slot, why).await;
        self.admission.release_eviction(id);
        if let Err(error) = self.withdraw_waiting(crate::conversations::uuid(id)?).await {
            tracing::warn!(conversation_id = %id, code = error.code(), "the waiting turns of a task that may not run stay for the admission pass");
        }
        // Nothing of the old runtime's may follow the run's end.
        self.services.links.remove(id)?;
        if let Err(error) = self.services.events.end_run_for(id, cause).await {
            tracing::warn!(conversation_id = %id, code = error.code(), "the end of a run whose task may not run wasn't recorded; the next start of the gateway does it");
        }
        if let Err(error) = retired {
            tracing::warn!(conversation_id = %id, code = error.code(),
                "the sandbox of a task that may not run wasn't removed; retrying it in the background");
            self.retire_later(id.clone(), slot.clone(), super::teardown::Then::Idle);
            return self.state_notice(id, SandboxState::Destroyed);
        }
        self.nudge_admission();
        self.after_retirement(id).await
    }

    /// Withdraws the waiting turns of every task that may not run, and ends the open run of each that waits for a place
    /// (GW-I-487). The removal of a right does that itself; this is for what an earlier release, or a gateway that died
    /// in between, left behind.
    pub(super) async fn withdraw_refused(&self) -> Result<(), GatewayError> {
        let (in_line, _) = self.line();
        let refused = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                let mut waiting = sqlx::query_scalar!(
                    "SELECT DISTINCT conversation_id AS \"conversation!\" FROM idempotency \
                     WHERE execution_status='queued' AND conversation_id IS NOT NULL"
                )
                .fetch_all(&mut *connection)
                .await?;
                let lined: Vec<Uuid> = in_line
                    .iter()
                    .copied()
                    .filter(|task| !waiting.contains(task))
                    .collect();
                waiting.extend(lined);
                may_run::refused(&mut connection, &waiting).await
            })
            .await?;
        for (task, why) in refused {
            // One task's failure never keeps the others' work waiting: this runs first in every admission pass.
            if let Err(error) = self.withdraw_waiting(task).await {
                tracing::warn!(conversation_id = %task, code = error.code(), "the waiting turns of a task that may not run stay for the next pass");
            }
            if in_line.contains(&task)
                && let Err(error) = self.end_waiting_run(task, why).await
            {
                tracing::warn!(conversation_id = %task, code = error.code(), "the run of a task that may not run waits for the next pass to end it");
            }
        }
        Ok(())
    }

    /// Withdraws each waiting wake of a channel that its agent isn't in any more or only reads now, or that has ended: one
    /// stored in the same moment as that change, which its withdrawal couldn't see (GW-I-649). It would get a sandbox for
    /// nothing, as the claim drops it by the same rule (`wake::gone`). Read without a lock: one that is claimed meanwhile
    /// waits no more, and is left.
    pub(super) async fn withdraw_left_wakes(&self) -> Result<(), GatewayError> {
        let tasks = self
            .bounded(async {
                let mut connection = self.services.pool.acquire().await?;
                // Every pass asks this: the key names the channel, so no frame is read for it.
                let waiting = sqlx::query!(
                    "SELECT key,user_id,conversation_id AS \"conversation!\" FROM idempotency \
                     WHERE execution_status='queued' AND conversation_id IS NOT NULL AND starts_with(key,$1)",
                    wake::KEY
                )
                .fetch_all(&mut *connection)
                .await?;
                let turns: Vec<_> = waiting
                    .iter()
                    .map(|turn| (turn.conversation, wake::channel_in(&turn.key)))
                    .collect();
                let gone = wake::gone(&mut connection, &turns).await?;
                let left: Vec<Turn> = waiting
                    .into_iter()
                    .zip(gone)
                    .filter(|(_, gone)| *gone)
                    .map(|(turn, _)| (turn.key, turn.user_id))
                    .collect();
                if left.is_empty() {
                    return Ok(Vec::new());
                }
                // A person's message may have a key of any words: only what is a wake by its frame is taken.
                let (keys, users): (Vec<String>, Vec<Uuid>) = left.into_iter().unzip();
                let (keys, users): (Vec<String>, Vec<Uuid>) = sqlx::query!(
                    "SELECT key,user_id,queued_frame FROM idempotency WHERE execution_status='queued' \
                     AND (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[]))",
                    &keys,
                    &users
                )
                .fetch_all(&mut *connection)
                .await?
                .into_iter()
                .filter(|turn| {
                    super::held::part(turn.queued_frame.as_deref())
                        .is_ok_and(|part| part.channel_wake.is_some())
                })
                .map(|turn| (turn.key, turn.user_id))
                .unzip();
                // Deleted, never kept as cancelled, as `wake::withdraw` does.
                Ok(sqlx::query_scalar!(
                    "DELETE FROM idempotency WHERE execution_status='queued' \
                     AND (key,user_id) IN (SELECT * FROM unnest($1::text[],$2::uuid[])) \
                     RETURNING conversation_id AS \"conversation!\"",
                    &keys,
                    &users
                )
                .fetch_all(&mut *connection)
                .await?)
            })
            .await?;
        for task in tasks {
            let id = conversation_id(task)?;
            self.notify_queue(&id, None).await;
            // The wake is gone all the same, and the pass goes on for the others.
            if let Err(error) = self.left_the_queue(&id).await {
                tracing::warn!(conversation_id = %id, code = error.code(), "slot queue notice not delivered");
            }
        }
        Ok(())
    }

    /// Ends the open run of `task`, which waits for a place (GW-I-478) and may not run: as a refused run ends, with
    /// `run.cancelled` in its history, but with no sandbox to remove and no place taken (GW-I-487). Then it leaves the
    /// line, and its open pages stop showing it queued. Only a task with neither a worker nor a sandbox record: a worker
    /// asks the rule itself, and a record left by the start is gone by the next pass.
    async fn end_waiting_run(&self, task: Uuid, why: MayNot) -> Result<(), GatewayError> {
        let id = conversation_id(task)?;
        let worked = self
            .slots
            .lock()
            .map_err(|_| GatewayError::StoreUnavailable)?
            .get(&id)
            .is_some_and(|slot| slot.running.load(Ordering::Acquire));
        let recorded = self
            .bounded(async {
                Ok(sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM sandbox_instances WHERE conversation_id=$1) AS \"granted!\"",
                    task
                )
                .fetch_one(&self.services.pool)
                .await?)
            })
            .await?;
        if worked || recorded {
            return Ok(());
        }
        // The end first: should it fail, the task stays in the line and the next pass tries again.
        self.services
            .events
            .end_run_for(&id, Some(end_cause(why)))
            .await?;
        self.leaves_the_line(&id);
        self.forget_position(&id)?;
        tracing::info!(conversation_id = %id, "the run of a task that may not run, waiting for a place, was ended");
        self.state_notice(&id, SandboxState::Destroyed)
    }

    /// Withdraws `task`'s waiting turns, unless it may run after all. The turns' rows come first and the rule is read
    /// without a lock: whoever takes the right away holds the share and then wants these rows. A row someone else holds
    /// is left, never waited for: a turn being claimed is asked about there, and the next pass takes the rest.
    async fn withdraw_waiting(&self, task: Uuid) -> Result<(), GatewayError> {
        let withdrawn = self
            .bounded(async {
                let mut transaction = self.services.pool.begin().await?;
                let turns: Vec<Turn> = sqlx::query!(
                    "SELECT key,user_id FROM idempotency WHERE conversation_id=$1 AND execution_status='queued' \
                     ORDER BY ordinal FOR UPDATE SKIP LOCKED",
                    task
                )
                .fetch_all(&mut *transaction)
                .await?
                .into_iter()
                .map(|row| (row.key, row.user_id))
                .collect();
                if turns.is_empty() {
                    return Ok(None);
                }
                let Some(why) = may_run::why_not(&mut transaction, task).await? else {
                    return Ok(None);
                };
                let count = turns.len();
                end_turns(&mut transaction, turns).await?;
                transaction.commit().await?;
                Ok(Some((why, count)))
            })
            .await?;
        if let Some((why, count)) = withdrawn {
            tracing::info!(conversation_id = %task, reason = ?why, count, "the waiting turns of a task that may not run were withdrawn");
            self.notify_queue(&conversation_id(task)?, None).await;
        }
        Ok(())
    }
}

fn conversation_id(task: Uuid) -> Result<ConversationId, GatewayError> {
    task.to_string()
        .parse()
        .map_err(|_| GatewayError::StoreUnavailable)
}
