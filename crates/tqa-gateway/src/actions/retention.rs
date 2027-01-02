use crate::{GatewayError, app::State};
use std::{sync::Arc, time::Duration};

pub(crate) fn start(state: &Arc<State>) {
    let owned = state.clone();
    state.tasks.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(
            owned.config.limits.idempotency_purge_seconds,
        ));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut quiet = crate::sweep_quiet::Quiet::new("idempotency retention sweep");
        loop {
            tokio::select! {biased;
                ()=owned.cancel.cancelled()=>break,
                _=interval.tick()=>{
                    let outcome = purge(&owned).await;
                    if !owned.cancel.is_cancelled() {
                        quiet.note(&outcome, tokio::time::Instant::now());
                    }
                },
            }
        }
    });
}

/// Keeps what still waits: for room, and a watcher's for an environment, however long that takes (GW-I-849). Also each turn that
/// carried a helper's brief while its team runs: whether the brief was read is known from them, and so is the next try's key
/// (GW-I-863). And a team's wake that was given up, while the team runs: without it the same old messages would wake their reader
/// again (GW-I-869).
async fn purge(state: &State) -> Result<(), GatewayError> {
    let seconds = f64::from(state.config.limits.idempotency_hours) * 3600.0;
    let batch = i64::from(state.config.limits.page_size);
    crate::io::bounded(state.config.io_timeout(),&state.cancel,async {
        sqlx::query!("DELETE FROM idempotency WHERE (key,user_id) IN (SELECT key,user_id FROM idempotency WHERE execution_status NOT IN ('queued','waiting') AND NOT (execution_status='failed' AND (execution_error IS NULL OR (execution_error = ANY($3) AND execution_cause IS DISTINCT FROM $4 AND (starts_with(key,'watcher-wake:') OR starts_with(key,'watchers-ended:')) AND EXISTS (SELECT 1 FROM conversations c WHERE c.id=conversation_id AND c.state='active')))) AND NOT ((starts_with(key,'team-start:') OR starts_with(key,'team-round:')) AND EXISTS (SELECT 1 FROM agent_team_members m JOIN agent_teams t ON t.id=m.team_id WHERE m.conversation_id=idempotency.conversation_id AND t.state='running')) AND NOT (execution_status='failed' AND execution_cause IS NOT DISTINCT FROM $4 AND starts_with(key,'team-wake:') AND EXISTS (SELECT 1 FROM agent_teams t WHERE t.state='running' AND (t.lead_conversation=idempotency.conversation_id OR EXISTS (SELECT 1 FROM agent_team_members m WHERE m.team_id=t.id AND m.conversation_id=idempotency.conversation_id)))) AND created_at<=CURRENT_TIMESTAMP-make_interval(secs=>$1::double precision) ORDER BY created_at LIMIT $2)",seconds,batch,&super::held::START_FAILED.map(str::to_owned),super::held::GIVEN_UP).execute(&state.pool).await?;
        Ok(())
    }).await
}
