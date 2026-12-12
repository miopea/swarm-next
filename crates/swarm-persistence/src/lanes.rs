//! Each blocked task's board lane, and the task it is Blocked by (ADR 0240).
//! A Review or a Draft behind a prerequisite names that task too, and every
//! such task carries who moves it next (ADR 0248). Merged work names the task
//! its release waits for (ADR 0280).
//!
//! The rules are the domain's [`BlockedLane::read`] and
//! [`LaneThrough::behind`]. This module only feeds them: from the tasks a
//! listing already holds, and for a prerequisite outside the listing, from one
//! read of that task, kept for the rest of the pass.

use std::collections::HashMap;

use rusqlite::OptionalExtension as _;
use swarm_domain::{BlockedLane, LaneStep, LaneThrough, Task, TaskId, TaskState};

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
        next_move_owner: task.next_move_owner,
        assigned_worker_id: task.assigned_worker_id,
        workspace: task.workspace.clone(),
    }
}

/// Whether `task` waits where a reading names what it waits on: Blocked, a
/// Review or a Draft behind a prerequisite that can still finish, or merged
/// work whose release waits for a task.
fn names_a_wait(task: &Task, held: &HashMap<TaskId, Vec<TaskId>>) -> bool {
    task.state == TaskState::Blocked
        || held.contains_key(&task.id)
        || (matches!(task.state, TaskState::Review | TaskState::Draft)
            && task
                .prerequisites
                .iter()
                .any(swarm_domain::TaskPrerequisite::outstanding))
}

/// Sets the lane of every blocked task in `tasks`: Blocked, naming the task
/// it waits on, while any prerequisite can still finish. A Review or a Draft
/// behind one names it too, with no lane (ADR 0248), and so does merged work
/// whose release waits for a task (ADR 0280).
///
/// # Errors
/// Returns a failure to read a prerequisite outside `tasks`.
pub(crate) fn name_blockers(
    connection: &rusqlite::Connection,
    tasks: &mut [Task],
) -> Result<(), TaskStoreError> {
    let mut held: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
    if tasks
        .iter()
        .any(|task| task.state == TaskState::AwaitingRelease)
    {
        for (parked, needed) in crate::release_holds::held_releases(connection)? {
            held.entry(parked).or_default().push(needed);
        }
    }
    if !tasks.iter().any(|task| names_a_wait(task, &held)) {
        return Ok(());
    }
    let mut known: HashMap<TaskId, Option<LaneStep>> = tasks
        .iter()
        .map(|task| {
            let mut step = step_of(task);
            if let Some(needed) = held.get(&task.id) {
                step.waits_on.clone_from(needed);
            }
            (task.id, Some(step))
        })
        .collect();
    let mut failure = None;
    for task in tasks.iter_mut() {
        if !names_a_wait(task, &held) {
            continue;
        }
        let Some(own) = known.get(&task.id).cloned().flatten() else {
            continue;
        };
        let mut lookup = |id| {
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
        };
        if task.state == TaskState::Blocked {
            let Some(reading) = BlockedLane::read(&own, &mut lookup) else {
                continue;
            };
            task.lane = Some(reading.lane);
            task.lane_through = reading.through;
        } else {
            task.lane_through = LaneThrough::behind(&own, &mut lookup);
        }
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
