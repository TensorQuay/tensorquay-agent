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

async fn purge(state: &State) -> Result<(), GatewayError> {
    let seconds = f64::from(state.config.limits.idempotency_hours) * 3600.0;
    let batch = i64::from(state.config.limits.page_size);
    crate::io::bounded(state.config.io_timeout(),&state.cancel,async {
        sqlx::query!("DELETE FROM idempotency WHERE (key,user_id) IN (SELECT key,user_id FROM idempotency WHERE execution_status NOT IN ('queued','waiting') AND NOT (execution_status='failed' AND execution_error IS NULL) AND created_at<=CURRENT_TIMESTAMP-make_interval(secs=>$1::double precision) ORDER BY created_at LIMIT $2)",seconds,batch).execute(&state.pool).await?;
        Ok(())
    }).await
}
