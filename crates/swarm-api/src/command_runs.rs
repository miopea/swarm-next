//! Sees command card runs over, from the supervisor's look at each worker
//! (ADR 0289).
//!
//! A grant is spent as its command starts, which is the run's start. Nothing
//! reports its end, and the tool call returning is not one: a command moved
//! to the background goes on after its call returns. So a run counts as over
//! once a look taken after it started finds its worker resting with nothing
//! in the background, the test the worker engine update uses before it stops
//! a worker, or once the session it ran in has ended.

use std::collections::HashMap;

use swarm_domain::WorkerSessionId;

use crate::{
    AppState, idle_engine_update::resting, provider_activity::ProviderSignals, task_store,
};

/// One pass. `looked_from` is the moment before the look that `observed`
/// holds began: a run that started after it may have started after its
/// worker was looked at, so that look says nothing about it. A run seen over
/// is stamped with the time after the look, never before its real end.
pub(super) fn advance(
    state: &AppState,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
    looked_from: i64,
) {
    let Ok(store) = task_store(state) else {
        return;
    };
    if let Err(error) = store.settle_command_runs_of_ended_sessions() {
        tracing::warn!(%error, "card runs of ended sessions could not be settled");
    }
    let open = match store.open_command_runs(looked_from) {
        Ok(open) => open,
        Err(error) => {
            tracing::warn!(%error, "open card runs could not be read");
            return;
        }
    };
    // Never before the look began, so a run that started before it always
    // ends after its start.
    let seen_at = crate::unix_timestamp().max(looked_from);
    for run in open {
        if run.started_at < looked_from && resting(observed.get(&run.session_id)) {
            match store.settle_command_run(run.decision_id, seen_at) {
                Ok(true) => tracing::info!(
                    decision_id = %run.decision_id,
                    started_at = run.started_at,
                    seen_at,
                    "a command card's run was seen over"
                ),
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    %error,
                    decision_id = %run.decision_id,
                    "a card run could not be settled"
                ),
            }
        }
    }
}
