//! Standing down the workers Queen put to sleep while they still had work open
//! (ADR 0295). The sleep itself is the store's record
//! ([`swarm_persistence::WorkerSleep`]); this ends the session once nothing
//! the worker started is open.

use swarm_persistence::SleepBy;

use crate::{AppState, task_store, unix_timestamp};

/// Stands down each worker being stood down whose session has nothing open:
/// no Active task, no command card waiting or running, nobody in its terminal,
/// and its terminal reading Resting. It is the same operation as Queen's sleep
/// and the operator's Stop, and records who asked and why.
pub(crate) async fn stand_down_due(state: &AppState) {
    let Ok(store) = task_store(state) else {
        return;
    };
    let due = match store.stand_downs_due(unix_timestamp()) {
        Ok(due) => due,
        Err(error) => {
            tracing::warn!(message = %error, "workers being stood down could not be read");
            return;
        }
    };
    if due.is_empty() {
        return;
    }
    let resting = state.resting_sessions().await;
    for worker in due {
        // A turn still painting, a question on screen, or a screen Swarm
        // cannot read is not cut off; the next pass looks again.
        if !resting.contains(&worker.session_id) {
            continue;
        }
        // Read again at the last moment: work that started since the list was
        // read is not interrupted.
        let still_due = store.stand_downs_due(unix_timestamp()).is_ok_and(|now| {
            now.iter().any(|again| {
                again.worker_id == worker.worker_id && again.session_id == worker.session_id
            })
        });
        if !still_due {
            continue;
        }
        let reason = worker
            .reason
            .clone()
            .unwrap_or_else(|| format!("{} put it to sleep", worker.by.who()));
        let by = match worker.by {
            SleepBy::Queen => "queen",
            SleepBy::Operator => "operator",
        };
        match crate::workers::stand_worker_down(state, worker.worker_id, Some((&reason, by))).await
        {
            Ok(_) => tracing::info!(
                worker_id = %worker.worker_id,
                worker = %worker.worker_name,
                reason,
                "stood down a worker put to sleep once nothing it started was open"
            ),
            Err(error) => tracing::warn!(
                worker_id = %worker.worker_id,
                message = %error.message,
                "a worker put to sleep could not be stood down"
            ),
        }
    }
}
