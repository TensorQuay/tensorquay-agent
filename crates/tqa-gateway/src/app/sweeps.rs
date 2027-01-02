//! What the gateway does by itself, again and again, for as long as it runs.
use super::State;
use std::sync::Arc;

/// Starts all of it.
pub(super) fn start(state: &Arc<State>) {
    crate::actions::start_retention(state);
    crate::actions::no_room::start(state);
    crate::actions::started_again::start(state);
    crate::telemetry::start_upkeep(state.telemetry.clone(), state.cancel.clone(), &state.tasks);
    state.events.start_hub_sweep(&state.tasks);
    crate::settings::follow(state);
    // Agent team members whose first turn a restart or a failed send cut short (ADR-0034): at start-up,
    // then every few seconds; a turn already sent replays, and one overdue fails with a notice.
    let owned = state.clone();
    state.tasks.spawn(async move {
        let mut every = tokio::time::interval(crate::teams::first_turn::SWEEP_EVERY);
        loop {
            tokio::select! {
                () = owned.cancel.cancelled() => break,
                _ = every.tick() => {}
            }
            if let Err(error) = crate::teams::first_turn::sweep(&owned).await {
                tracing::warn!(code = error.code(), "members' first turns weren't checked");
            }
        }
    });
    // Agent teams' liveness and stopping (ADR-0034 points 9-11): nothing at all while agent teams are off.
    crate::teams::reconciler::start(state);
    crate::workspaces::start_upkeep(state);
    crate::secrets::rotation::start(state);
    crate::secrets::reads::start(state);
    crate::channels::sweep::start(state);
    crate::channels::files::start(state);
    crate::purge::start(state);
    crate::auth::looking::start(state);
    crate::heads::start(state);
    crate::teams::changed::start(state);
    // Watchers' reports that wait although their task's last run ended well (ADR-0048).
    crate::watchers::waiting::start(state);
}
