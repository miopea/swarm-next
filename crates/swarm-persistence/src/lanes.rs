//! Each blocked task's board lane, and the task it is Blocked by (ADR 0240).
//!
//! The rule is the domain's [`BlockedLane::read`]. This module only feeds it:
//! from the tasks a listing already holds, and for a prerequisite outside the
//! listing, from one read of that task, kept for the rest of the pass.

use std::collections::HashMap;

use rusqlite::OptionalExtension as _;
use swarm_domain::{BlockedLane, LaneStep, Task, TaskId, TaskState};

use crate::{TaskStore, TaskStoreError, task_from_row};

/// A task as the lane reading sees it.
fn step_of(task: &Task) -> LaneStep {
    LaneStep {
        state: task.state,
        title: task.title.clone(),
        wait: task.wait.clone(),
        blocked_until: task.blocked_until,
        waits_on: task
            .prerequisites
            .iter()
            .filter(|prerequisite| prerequisite.outstanding())
            .map(|prerequisite| prerequisite.prerequisite_id)
            .collect(),
        check_holds: task.check.as_ref().is_some_and(|check| check.holding),
        checks: task.check.as_ref().map(|check| check.checks_task_id),
    }
}

/// Sets the lane of every blocked task in `tasks`: Blocked, naming the task
/// it waits on, while any prerequisite can still finish.
///
/// # Errors
/// Returns a failure to read a prerequisite outside `tasks`.
pub(crate) fn name_blockers(
    connection: &rusqlite::Connection,
    tasks: &mut [Task],
) -> Result<(), TaskStoreError> {
    if !tasks.iter().any(|task| task.state == TaskState::Blocked) {
        return Ok(());
    }
    let mut known: HashMap<TaskId, Option<LaneStep>> = tasks
        .iter()
        .map(|task| (task.id, Some(step_of(task))))
        .collect();
    let mut failure = None;
    for task in tasks.iter_mut() {
        let Some(own) = known.get(&task.id).cloned().flatten() else {
            continue;
        };
        let Some(reading) = BlockedLane::read(&own, |id| {
            if let Some(step) = known.get(&id) {
                return step.clone();
            }
            let step = match read_one(connection, id) {
                Ok(task) => task.as_ref().map(step_of),
                Err(error) => {
                    failure.get_or_insert(error);
                    None
                }
            };
            known.insert(id, step.clone());
            step
        }) else {
            continue;
        };
        task.lane = Some(reading.lane);
        task.lane_through = reading.through;
    }
    failure.map_or(Ok(()), Err)
}

/// One task outside the listing, or none when it is removed or unknown.
fn read_one(connection: &rusqlite::Connection, id: TaskId) -> Result<Option<Task>, TaskStoreError> {
    let sql = format!(
        "{projection}\n            WHERE t.id = ?1 AND t.removed_at IS NULL",
        projection = TaskStore::TASK_PROJECTION,
    );
    Ok(connection
        .query_row(&sql, [id.to_string()], task_from_row)
        .optional()?)
}
