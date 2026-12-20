//! Workers in one repository share its untouched work (ADR 0198).
//!
//! A repository is shared while two or more counting workers work in it. Queen
//! routing a task to one of them makes it Shared: it has no holder and names
//! the repository instead. Each delivery pass hands Shared Ready work to the
//! first of that repository's workers to rest with no better-placed work of
//! its own, in one transaction per hand-over, so no task is ever taken twice.
//!
//! The history lines are the existing `assigned` and `unassigned` kinds with a
//! sentence on each, so the domain, and with it the worker engine build, is
//! unchanged. What a line means for routing is kept beside it in
//! `task_routes`: a pin, which stays while it holds, or a hand-over, which
//! stays while its worker is about to start it.
//!
//! Ready work nobody has started returns to Shared whatever gave it to one
//! worker, unless the operator chose that worker or a pin on it still holds
//! (ADR 0282). Started work returns only when Queen returns it (ADR 0316):
//! Swarm leaves it with the worker that started it (ADR 0325).

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use swarm_domain::{
    ControlRoomEventKind, ProviderKind, Task, TaskActivityActor, TaskActivityActorKind, TaskId,
    TaskState, WorkerId, WorkerSessionId,
};

use crate::returned_to_shared::{answered_by_queen_to_holder, bound_to_holders_session};
use crate::{TaskStore, TaskStoreError, assign_task_within, insert_control_room_event};

/// The longest reason a pin may carry, in characters.
pub const MAX_PIN_REASON_CHARS: usize = 500;

/// Hand-overs one pass may make. A pass makes at most one per worker, and each
/// worker it gives a task to holds Ready work afterwards, so the loop ends by
/// itself; this bounds it anyway.
const MAX_HAND_OVERS_PER_PASS: usize = 64;

/// A profile that counts towards its repository's workers: a live worker
/// profile that is neither ephemeral, a system role, nor a connection's.
/// Queen and Scout never count.
macro_rules! sharer {
    ($profile:literal) => {
        concat!(
            $profile,
            ".role = 'worker' AND ",
            $profile,
            ".archived_at IS NULL AND ",
            $profile,
            ".system_role IS NULL AND ",
            $profile,
            ".ephemeral = 0 AND ",
            $profile,
            ".connection_client_id IS NULL AND ",
            $profile,
            ".repository IS NOT NULL"
        )
    };
}
pub(crate) use sharer;

/// Whether shared Ready work aliased `$task` is Queen's to move, read at
/// `$now` (ADR 0244). Shared work is Swarm's to hand over while one of its
/// repository's workers is live (ADR 0198), with two exceptions:
///
/// - no worker of its repository that takes shared work is live, so nobody
///   Swarm could hand it to (a worker the operator keeps out of shared work
///   takes none, ADR 0330);
/// - it heads its repository's queue, something in that queue has waited
///   Ready two hours, and a worker of that repository that takes shared work
///   is asleep that Swarm would let her wake (ADR 0273). Queen decides whether that worker wakes.
///   The head is the one Swarm hands over next (ADR 0262), and the wait is the
///   queue's longest, so important work that keeps arriving does not start the
///   two hours again.
///
/// A sleeping spare worker that an order or the plan's usage holds is not one
/// she can wake, so it does not make the queue hers: the live worker has it.
/// Measured 2026-12-12: 253 of her 689 holds in 36 hours, on 69 tasks, only
/// said that a worker stays asleep.
///
/// Only the head counts, so a queue of 88 is one task on her list, not 88.
/// Measured 2026-12-11: 88 tasks waited up to 20 hours behind the one worker
/// of three still running, and nothing named anyone who would wake another.
///
/// The task projection reads this for the next move's owner, and Queen's wake
/// reads it for her list, so the two cannot disagree.
macro_rules! shared_work_for_queen {
    ($task:literal, $now:literal) => {
        concat!(
            "(",
            $task,
            ".state = 'ready' AND ",
            $task,
            ".shared_repository IS NOT NULL
              AND (NOT EXISTS (SELECT 1 FROM worker_profiles sharer
                       JOIN worker_sessions live
                         ON live.worker_id = sharer.id AND live.ended_at IS NULL
                       WHERE sharer.repository = ",
            $task,
            ".shared_repository AND sharer.no_shared_work = 0 AND ",
            $crate::shared_tasks::sharer!("sharer"),
            ")
                   OR ((SELECT MIN(",
            $crate::shared_tasks::ready_since!("waited"),
            ") FROM tasks waited WHERE waited.shared_repository = ",
            $task,
            ".shared_repository AND waited.state = 'ready' AND waited.removed_at IS NULL)
                       <= ",
            $now,
            " - 7200
                       AND EXISTS (SELECT 1 FROM worker_profiles sleeper
                           WHERE sleeper.repository = ",
            $task,
            ".shared_repository AND sleeper.no_shared_work = 0 AND ",
            $crate::shared_tasks::sharer!("sleeper"),
            " AND NOT EXISTS (SELECT 1 FROM worker_sessions awake
                                  WHERE awake.worker_id = sleeper.id
                                    AND awake.ended_at IS NULL)
                             AND sleeper.id NOT IN (SELECT worker_id FROM held_spare_workers))
                       AND ",
            $task,
            ".id IS (SELECT head.id FROM tasks head
                           WHERE head.shared_repository = ",
            $task,
            ".shared_repository
                             AND head.state = 'ready' AND head.removed_at IS NULL
                           ORDER BY ",
            $crate::ready_order::ready_place!("head"),
            ", ",
            $crate::shared_tasks::ready_since!("head"),
            ", head.id
                           LIMIT 1))))"
        )
    };
}
pub(crate) use shared_work_for_queen;

/// When the task aliased `$task` last became Ready, or its creation when no
/// move is recorded. Setting it aside is not becoming Ready: it keeps the age
/// it was handed out with, so it goes after nothing it was ahead of (ADR 0270).
macro_rules! ready_since {
    ($task:literal) => {
        concat!(
            "COALESCE((SELECT max(entry.occurred_at) FROM task_activity entry
                 WHERE entry.task_id = ",
            $task,
            ".id AND entry.to_state = 'ready' AND entry.from_state IS NOT 'active'
                   AND entry.kind IN ('created', 'state_changed')), ",
            $task,
            ".created_at)"
        )
    };
}
pub(crate) use ready_since;

/// Whether the task aliased `$task` is a hand-over its holder has not yet
/// moved: the latest routing line is Swarm handing it to that worker, and its
/// state has not changed since. Such work starts Active when its brief reaches
/// the worker (ADR 0287).
macro_rules! fresh_hand_over {
    ($task:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_routes route
                 JOIN task_activity routed ON routed.sequence = route.activity_sequence
                 WHERE route.task_id = ",
            $task,
            ".id AND route.route = 'handed_over' AND route.worker_id = ",
            $task,
            ".assigned_worker_id
                   AND routed.sequence = (SELECT max(entry.sequence) FROM task_activity entry
                       WHERE entry.task_id = ",
            $task,
            ".id AND entry.kind IN ('assigned', 'unassigned'))
                   AND NOT EXISTS (SELECT 1 FROM task_activity moved
                       WHERE moved.task_id = ",
            $task,
            ".id AND moved.kind = 'state_changed' AND moved.sequence > routed.sequence))"
        )
    };
}
pub(crate) use fresh_hand_over;

/// Whether this task is a hand-over its holder has not yet moved, so its brief
/// says Swarm starts it (ADR 0287).
pub(crate) fn is_fresh_hand_over(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
) -> Result<bool, TaskStoreError> {
    Ok(transaction.query_row(
        concat!(
            "SELECT ",
            fresh_hand_over!("t"),
            " FROM tasks t WHERE t.id = ?1"
        ),
        [task_id.to_string()],
        |row| row.get(0),
    )?)
}

const SCHEMA: &str = "
    CREATE INDEX IF NOT EXISTS tasks_shared_by_repository
        ON tasks(shared_repository, state) WHERE shared_repository IS NOT NULL;
    -- What a routing line in task_activity meant. Only the two that change
    -- what happens later are kept: a pin never returns to Shared, and a
    -- hand-over returns when its worker stops before starting it.
    CREATE TABLE IF NOT EXISTS task_routes (
        activity_sequence INTEGER PRIMARY KEY REFERENCES task_activity(sequence) ON DELETE CASCADE,
        task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
        route TEXT NOT NULL CHECK (route IN ('pinned', 'handed_over')),
        worker_id TEXT NOT NULL,
        repository TEXT CHECK ((route = 'handed_over') = (repository IS NOT NULL)),
        reason TEXT CHECK ((route = 'pinned') = (reason IS NOT NULL)
                           AND (reason IS NULL OR length(reason) BETWEEN 1 AND 500))
    );
    CREATE INDEX IF NOT EXISTS task_routes_by_task ON task_routes(task_id, activity_sequence);
    -- A Shared task has no holder and is Draft, Ready or Blocked. Any path
    -- that gives it a holder, or moves it anywhere else, takes it out of its
    -- repository's shared work, so no path has to remember to.
    CREATE TRIGGER IF NOT EXISTS shared_task_leaves_with_a_holder
        AFTER UPDATE OF assigned_worker_id ON tasks
        WHEN NEW.assigned_worker_id IS NOT NULL AND NEW.shared_repository IS NOT NULL
        BEGIN UPDATE tasks SET shared_repository = NULL WHERE id = NEW.id; END;
    CREATE TRIGGER IF NOT EXISTS shared_task_leaves_on_moving_on
        AFTER UPDATE OF state ON tasks
        WHEN NEW.shared_repository IS NOT NULL AND NEW.state NOT IN ('draft', 'ready', 'blocked')
        BEGIN UPDATE tasks SET shared_repository = NULL WHERE id = NEW.id; END;
    CREATE TRIGGER IF NOT EXISTS shared_task_has_no_holder
        BEFORE UPDATE OF shared_repository ON tasks
        WHEN NEW.shared_repository IS NOT NULL
         AND (NEW.assigned_worker_id IS NOT NULL OR NEW.state NOT IN ('draft', 'ready', 'blocked'))
        BEGIN SELECT RAISE(ABORT, 'a shared task has no holder and is Draft, Ready or Blocked'); END;
";

/// Adds the repository a worker works in, the repository a Shared task waits
/// in, and the rules that keep a Shared task holderless.
pub(crate) fn migrate_shared_tasks(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::add_column_once(
        transaction,
        "worker_profiles",
        "repository",
        "TEXT CHECK (repository IS NULL OR length(repository) BETWEEN 1 AND 4096)",
        version,
    )?;
    crate::add_column_once(transaction, "tasks", "shared_repository", "TEXT", version)?;
    transaction.execute_batch(SCHEMA)
}

/// One of the workers a Shared task is shared with.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SharedTaskWorker {
    pub id: WorkerId,
    pub name: String,
}

/// Where a Shared task waits, and for whom.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SharedTaskMark {
    /// The repository's git common directory, as git printed it.
    pub repository: String,
    /// The repository's folder name, for people.
    pub label: String,
    /// Its counting workers, in the order Swarm offers them work.
    pub workers: Vec<SharedTaskWorker>,
}

/// A repository two or more workers share, as a worker's roster entry names it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SharedRepository {
    /// The repository's git common directory, as git printed it.
    pub repository: String,
    /// The repository's folder name, for people.
    pub label: String,
}

/// A pin, while its task is still with the worker it was pinned to.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TaskPin {
    pub worker_id: WorkerId,
    pub reason: String,
}

/// What assigning a task did (ADR 0198, Decision 6; ADR 0200).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskRouting {
    /// The named worker's repository is shared, so the task is too.
    /// `declined_pin` says Queen asked for a pin that was not applied: every
    /// worker of the repository is the same kind of worker (ADR 0200).
    Shared {
        mark: SharedTaskMark,
        declined_pin: bool,
    },
    /// The task went to the named worker alone, for the reason given.
    Pinned { reason: String },
    /// The task went to the named worker, as every assignment did before.
    Assigned,
}

/// The routing marks a board or task list shows beside each task.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TaskRouteMarks {
    pub shared: HashMap<TaskId, SharedTaskMark>,
    pub pins: HashMap<TaskId, TaskPin>,
}

/// What one delivery pass did with shared work.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SharedWorkPass {
    pub handed_over: Vec<(TaskId, WorkerId)>,
    pub returned: Vec<TaskId>,
    /// Ready work nobody held that this pass shared or assigned (ADR 0201).
    pub routed: Vec<(TaskId, crate::ReadyRouting)>,
    /// The due checks given to a worker, and those that became a task.
    pub checks: Vec<crate::CheckMove>,
}

impl TaskStore {
    /// Records the repository a worker's workspace belongs to, or that git
    /// could read none. Returns whether it changed.
    ///
    /// # Errors
    /// Returns an error for an unknown worker or unavailable storage.
    pub fn set_worker_repository(
        &self,
        worker_id: WorkerId,
        repository: Option<&str>,
    ) -> Result<bool, TaskStoreError> {
        let repository = repository.filter(|path| (1..=4096).contains(&path.len()));
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let current: Option<Option<String>> = transaction
            .query_row(
                "SELECT repository FROM worker_profiles WHERE id = ?1",
                [worker_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let current = current.ok_or(TaskStoreError::WorkerNotFound)?;
        if current.as_deref() == repository {
            return Ok(false);
        }
        transaction.execute(
            "UPDATE worker_profiles SET repository = ?2 WHERE id = ?1",
            params![worker_id.to_string(), repository],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        transaction.commit()?;
        Ok(true)
    }

    /// Routes a task as Queen or the operator named it (ADR 0198, Decision 6).
    ///
    /// With a pin reason the task goes to the named worker alone, where a pin
    /// holds: the operator chose it, the repository's workers are not all the
    /// same kind (ADR 0200), or the task is a Check, which can need what the
    /// worker that did the work has (ADR 0282). Otherwise, where that worker's repository is
    /// shared and the task is untouched, it becomes Shared, and a pin Queen
    /// asked for is reported as declined. Anything else is assigned as before.
    ///
    /// A task the operator chose a worker for moves only on their word
    /// (ADR 0333): routing it to that worker keeps their choice, and routing
    /// it anywhere else is refused.
    ///
    /// # Errors
    /// Returns an error for an invalid pin reason, for a move the operator's
    /// choice holds against, and every error assigning returns.
    pub fn route_task_as(
        &self,
        id: TaskId,
        worker_id: WorkerId,
        pin_reason: Option<&str>,
        actor: &TaskActivityActor,
    ) -> Result<(Task, TaskRouting), TaskStoreError> {
        let pin_reason = pin_reason.map(valid_pin_reason).transpose()?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        if let Some(kept) =
            crate::operators_choice::hold_to_operators_choice(&transaction, id, worker_id, actor)?
        {
            transaction.commit()?;
            drop(connection);
            return Ok((self.get_task(id)?, kept));
        }
        let shared = shared_repository_mark(&transaction, worker_id)?;
        let pin_holds = match &shared {
            Some(mark) => {
                actor.kind == TaskActivityActorKind::Operator
                    || workers_differ_in_kind(&transaction, &mark.repository)?
            }
            None => false,
        };
        let routing = if let (Some(reason), true) = (pin_reason, pin_holds) {
            let chosen = actor.kind == TaskActivityActorKind::Operator;
            pin_within(&transaction, id, worker_id, actor, reason, chosen)?;
            TaskRouting::Pinned {
                reason: reason.to_owned(),
            }
        } else if let Some(mark) = shared
            && untouched(&transaction, id)?
        {
            share_within(&transaction, id, worker_id, &mark, actor, "")?;
            TaskRouting::Shared {
                mark,
                declined_pin: pin_reason.is_some(),
            }
        } else {
            assign_task_within(&transaction, id, worker_id, actor, "")?;
            TaskRouting::Assigned
        };
        transaction.commit()?;
        drop(connection);
        Ok((self.get_task(id)?, routing))
    }

    /// Settles shared work for one delivery pass (ADR 0198, Decisions 9 to 14).
    ///
    /// First a handed-over task whose worker stopped before starting it
    /// returns to Shared, and so does every other Ready task nobody has
    /// started that one worker holds without a reason (ADR 0282).
    /// Ready work nobody holds is routed by its repository (ADR 0201), so what
    /// it shares is handed over in the same pass. Then each Shared Ready task,
    /// in ranked order (ADR 0262), goes to the first of its repository's
    /// workers that takes shared work (ADR 0330), is live, in `resting`,
    /// unengaged, admitted by presence, holds no Active task, and has no Ready
    /// task of its own that is briefed or placed better (ADR 0265). A due check is given out the same way,
    /// after placed and urgent work and before the rest (ADR 0324).
    /// Each hand-over is its own transaction, and it takes the task only where
    /// the task is still Shared, so two passes cannot both take one task.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable. Hand-overs already
    /// committed stay committed.
    pub fn settle_shared_work(
        &self,
        now: i64,
        resting: &HashSet<WorkerSessionId>,
    ) -> Result<SharedWorkPass, TaskStoreError> {
        let mut returned = self.return_untouched_work_of_stopped_workers()?;
        returned.extend(self.return_held_work_nobody_started()?);
        let routed = self.route_unheld_ready_work()?;
        let mut pass = SharedWorkPass {
            returned,
            routed,
            ..SharedWorkPass::default()
        };
        self.end_stale_check_hand_outs(now, resting)?;
        for _ in 0..MAX_HAND_OVERS_PER_PASS {
            let mut connection = self.connection()?;
            let transaction = connection.transaction()?;
            crate::ready_order::refresh_and_announce(&transaction, now)?;
            let workers = free_workers(&transaction, now, resting)?;
            let hand_over = next_hand_over(&transaction, &workers)?;
            if !hand_over.as_ref().is_some_and(|next| next.before_a_check)
                && let Some(moved) = crate::check_hand_outs::next(&transaction, now, &workers)?
            {
                transaction.commit()?;
                pass.checks.push(moved);
                continue;
            }
            let Some(hand_over) = hand_over else {
                // Nothing to hand over, and the order is still the new one.
                transaction.commit()?;
                break;
            };
            if !hand_over_within(&transaction, &hand_over)? {
                break;
            }
            transaction.commit()?;
            pass.handed_over
                .push((hand_over.task_id, hand_over.worker_id));
        }
        Ok(pass)
    }

    /// The Shared mark and pin of every open task that has one.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable.
    pub fn task_route_marks(&self) -> Result<TaskRouteMarks, TaskStoreError> {
        let connection = self.connection()?;
        let mut marks = TaskRouteMarks::default();
        let shared = {
            let mut statement = connection.prepare(
                "SELECT id, shared_repository FROM tasks
                 WHERE shared_repository IS NOT NULL AND removed_at IS NULL",
            )?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut repositories: HashMap<String, SharedTaskMark> = HashMap::new();
        for (task_id, repository) in shared {
            if !repositories.contains_key(&repository) {
                let mark = repository_mark(&connection, &repository)?;
                repositories.insert(repository.clone(), mark);
            }
            if let Some(mark) = repositories.get(&repository) {
                marks.shared.insert(parse_task_id(&task_id)?, mark.clone());
            }
        }
        let mut statement = connection.prepare(
            "SELECT t.id, route.worker_id, route.reason
             FROM tasks t
             JOIN task_routes route ON route.task_id = t.id AND route.route = 'pinned'
               AND route.worker_id = t.assigned_worker_id
               AND route.activity_sequence = (SELECT max(entry.sequence) FROM task_activity entry
                   WHERE entry.task_id = t.id AND entry.kind IN ('assigned', 'unassigned'))
             WHERE t.removed_at IS NULL AND t.state NOT IN ('completed', 'abandoned')",
        )?;
        let pins = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (task_id, worker_id, reason) in pins {
            marks.pins.insert(
                parse_task_id(&task_id)?,
                TaskPin {
                    worker_id: parse_worker_id(&worker_id)?,
                    reason,
                },
            );
        }
        Ok(marks)
    }

    /// The shared repository of each worker in one: a counting worker whose
    /// repository has two or more counting workers (ADR 0198, Decision 3).
    ///
    /// # Errors
    /// Returns an error when storage is unavailable.
    pub fn shared_repositories(
        &self,
    ) -> Result<HashMap<WorkerId, SharedRepository>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(concat!(
            "SELECT profile.id, profile.repository FROM worker_profiles profile
             WHERE ",
            sharer!("profile"),
            " AND (SELECT count(*) FROM worker_profiles other
                   WHERE other.repository = profile.repository AND ",
            sharer!("other"),
            ") >= 2"
        ))?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(worker_id, repository)| {
                Ok((
                    parse_worker_id(&worker_id)?,
                    SharedRepository {
                        label: repository_label(&repository),
                        repository,
                    },
                ))
            })
            .collect()
    }

    /// Point 14: a task Swarm handed to a worker that has not started it, and
    /// whose worker has no live session, returns to its repository's shared
    /// work. Pinned work never does: its last routing line is the pin.
    fn return_untouched_work_of_stopped_workers(&self) -> Result<Vec<TaskId>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let candidates = {
            let mut statement = transaction.prepare(concat!(
                "SELECT t.id, route.repository, coalesce(profile.name, t.assigned_worker_id)
                 FROM tasks t
                 JOIN task_routes route ON route.task_id = t.id AND route.route = 'handed_over'
                   AND route.worker_id = t.assigned_worker_id
                   AND route.activity_sequence = (SELECT max(entry.sequence) FROM task_activity entry
                       WHERE entry.task_id = t.id AND entry.kind IN ('assigned', 'unassigned'))
                 LEFT JOIN worker_profiles profile ON profile.id = t.assigned_worker_id
                 WHERE t.state = 'ready' AND t.removed_at IS NULL
                   AND NOT EXISTS (SELECT 1 FROM task_activity started
                       WHERE started.task_id = t.id AND started.kind = 'state_changed'
                         AND started.to_state IN ('active', 'review', 'awaiting_release'))
                   AND NOT EXISTS (SELECT 1 FROM worker_sessions live
                       WHERE live.worker_id = t.assigned_worker_id AND live.ended_at IS NULL)
                   AND (SELECT count(*) FROM worker_profiles other
                        WHERE other.repository = route.repository AND ",
                sharer!("other"),
                ") >= 2
                 ORDER BY t.position, t.id"
            ))?;
            statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut returned = Vec::with_capacity(candidates.len());
        for (task_id, repository, worker) in candidates {
            let id = parse_task_id(&task_id)?;
            release_holder(&transaction, id)?;
            transaction.execute(
                "UPDATE tasks SET assigned_worker_id = NULL, shared_repository = ?2,
                     updated_at = unixepoch()
                 WHERE id = ?1",
                params![task_id, repository],
            )?;
            transaction.execute(
                "INSERT INTO task_activity (task_id, kind, actor_kind, note)
                 VALUES (?1, 'unassigned', 'system', ?2)",
                params![
                    task_id,
                    format!(
                        "Returned to the shared work of {}: {worker} stopped before starting it.",
                        repository_label(&repository)
                    )
                ],
            )?;
            returned.push(id);
        }
        if !returned.is_empty() {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(returned)
    }

    /// ADR 0282: in a shared repository, Ready work nobody has started is
    /// shared, whatever gave it to one worker: an assignment from before work
    /// was shared, a follow-up, or a block that worker put on it before
    /// starting. `HeldUnstarted::returns` says what stays.
    ///
    /// Blocked work nobody has started returns too, with its wait (ADR 0324).
    /// Until then it kept its holder until it was Ready again, so a board of
    /// waiting work read as one worker's.
    fn return_held_work_nobody_started(&self) -> Result<Vec<TaskId>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let held = held_unstarted_work(&transaction)?;
        let mut returned = Vec::new();
        for (held, why) in held
            .iter()
            .filter_map(|held| Some((held, held.returns()?)))
            .take(MAX_HAND_OVERS_PER_PASS)
        {
            let id = parse_task_id(&held.task_id)?;
            release_pinned_holder(&transaction, id, &held.holder)?;
            transaction.execute(
                "UPDATE tasks SET assigned_worker_id = NULL, shared_repository = ?2,
                     updated_at = unixepoch()
                 WHERE id = ?1",
                params![held.task_id, held.repository],
            )?;
            transaction.execute(
                "INSERT INTO task_activity (task_id, kind, actor_kind, note)
                 VALUES (?1, 'unassigned', 'system', ?2)",
                params![
                    held.task_id,
                    format!(
                        "Returned to the shared work of {}: {why}",
                        repository_label(&held.repository)
                    )
                ],
            )?;
            returned.push(id);
        }
        if !returned.is_empty() {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(returned)
    }

    /// Whether a task waits in its repository's shared work (ADR 0198). Such a
    /// task has no holder, and its repository's workers owe it.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable.
    pub fn task_is_shared(&self, id: TaskId) -> Result<bool, TaskStoreError> {
        Ok(self
            .connection()?
            .query_row(
                "SELECT shared_repository IS NOT NULL FROM tasks WHERE id = ?1",
                [id.to_string()],
                |row| row.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Starts work Swarm handed over once its brief has reached the worker
    /// (ADR 0287).
    ///
    /// A worker handed shared work used to move it to Active itself. One that
    /// began without doing so worked with nothing Active, and its task could
    /// go back to the shared work and on to a second worker. Swarm already
    /// knows the moment the brief lands, so it makes the move there. Only a
    /// delivered brief starts it: a failed or uncertain one leaves the task
    /// Ready and shareable, so nothing is ever Active with nobody on it.
    ///
    /// # Errors
    /// Returns an error when storage is unavailable. A move the lifecycle
    /// refuses is not an error: the task stays Ready, and the result says why.
    pub fn start_delivered_hand_over(
        &self,
        assignment_id: &str,
        generation: i64,
    ) -> Result<DeliveryStart, TaskStoreError> {
        let found: Option<(String, String)> = self
            .connection()?
            .query_row(
                concat!(
                    "SELECT t.id, profile.name FROM task_dispatches td
                     JOIN task_assignments assignment
                       ON assignment.id = td.assignment_id AND assignment.released_at IS NULL
                     JOIN tasks t ON t.id = td.task_id AND t.assigned_worker_id = td.worker_id
                     JOIN worker_profiles profile ON profile.id = td.worker_id
                     WHERE td.assignment_id = ?1 AND td.generation = ?2
                       AND td.state = 'delivered'
                       AND t.state = 'ready' AND t.removed_at IS NULL AND ",
                    fresh_hand_over!("t")
                ),
                params![assignment_id, generation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((task_id, worker)) = found else {
            return Ok(DeliveryStart::Ineligible);
        };
        let id = parse_task_id(&task_id)?;
        match self.transition_task_inner(
            id,
            TaskState::Active,
            &format!(
                "Swarm started this when its brief reached {worker}, which it had handed this \
                 shared task to (ADR 0287)."
            ),
            None,
            &TaskActivityActor::system(),
        ) {
            Ok(_) => Ok(DeliveryStart::Started(id)),
            Err(TaskStoreError::Sql(error)) => Err(TaskStoreError::Sql(error)),
            Err(refused) => Ok(DeliveryStart::Refused {
                task_id: id,
                reason: refused.to_string(),
            }),
        }
    }
}

/// What a delivery did to the work it was about: a hand-over's brief
/// (ADR 0287), or the brief or a message on work that came back from its wait
/// (ADR 0302).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeliveryStart {
    /// It was not work a delivery starts, or it was not delivered.
    Ineligible,
    /// Swarm moved the task to Active.
    Started(TaskId),
    /// The lifecycle refused the move, so the task stays Ready.
    Refused { task_id: TaskId, reason: String },
}

/// A Ready or Blocked task nobody has started that one worker of a shared
/// repository holds, and how it came to hold it.
struct HeldUnstarted {
    task_id: String,
    holder: String,
    holder_name: String,
    repository: String,
    /// What the latest routing line meant, where that is kept.
    route: Option<String>,
    /// Who made that line: `operator` for a choice of theirs Queen or a
    /// worker relayed too (ADR 0333).
    routed_by: Option<String>,
    /// Whether it has moved since, such as into a block and back.
    moved_since: bool,
    /// Whether a pin Queen made still holds: its repository's workers run more
    /// than one kind of provider.
    pin_holds: bool,
    /// `busy` at work on another task, `free`, or `kept_out` of shared work
    /// by the operator (ADR 0330), whatever it is doing.
    holder_is: String,
}

impl HeldUnstarted {
    /// Why it goes back to its repository's shared work, or `None` when its
    /// holder keeps it. What waits on Queen's answer or runs in its holder's
    /// session was left out before this. Three more things keep it (ADR 0282):
    ///
    /// - the operator chose the worker;
    /// - Queen pinned it where the workers differ in kind (ADR 0200);
    /// - Swarm has just handed it over, and the worker is about to start it,
    ///   unless the operator has since kept that worker out of shared work
    ///   (ADR 0330).
    fn returns(&self) -> Option<String> {
        let label = repository_label(&self.repository);
        let worker = &self.holder_name;
        if self.routed_by.as_deref() == Some("operator") {
            return None;
        }
        match self.route.as_deref() {
            Some("pinned") if self.pin_holds => None,
            Some("pinned") => Some(format!(
                "untouched work is no longer pinned to {worker}. Every worker of {label} is the \
                 same kind, so any of them can take it (ADR 0200)."
            )),
            Some("handed_over") if self.holder_is == "kept_out" => Some(format!(
                "the operator keeps {worker} out of shared work, so whoever is free takes it \
                 (ADR 0330)."
            )),
            Some("handed_over") if !self.moved_since => (self.holder_is == "busy").then(|| {
                format!(
                    "{worker} started other work before it, so whoever is free takes it (ADR 0282)."
                )
            }),
            _ => Some(format!(
                "nobody has started it, so it does not wait for {worker} alone (ADR 0282)."
            )),
        }
    }
}

/// Every task [`HeldUnstarted`] describes, in board order, but for what only
/// its holder can settle (ADR 0316): a wait on Queen's answer, which goes to
/// its holder, and a command card, grant or GO, which runs in its session.
fn held_unstarted_work(
    transaction: &rusqlite::Transaction<'_>,
) -> Result<Vec<HeldUnstarted>, TaskStoreError> {
    let mut statement = transaction.prepare(concat!(
        "SELECT t.id, t.assigned_worker_id, profile.name, profile.repository,
                route.route,
                CASE WHEN route.operators_choice = 1 THEN 'operator' ELSE routed.actor_kind END,
                EXISTS (SELECT 1 FROM task_activity moved
                    WHERE moved.task_id = t.id AND moved.kind = 'state_changed'
                      AND moved.sequence > routed.sequence),
                (SELECT count(DISTINCT other.provider) FROM worker_profiles other
                 WHERE other.repository = profile.repository AND ",
        sharer!("other"),
        ") > 1,
                CASE WHEN profile.no_shared_work = 1 THEN 'kept_out'
                     WHEN EXISTS (SELECT 1 FROM tasks busy
                         WHERE busy.assigned_worker_id = t.assigned_worker_id
                           AND busy.state = 'active' AND busy.removed_at IS NULL) THEN 'busy'
                     ELSE 'free' END
         FROM tasks t
         JOIN worker_profiles profile ON profile.id = t.assigned_worker_id AND ",
        sharer!("profile"),
        " LEFT JOIN task_activity routed ON routed.sequence = (
             SELECT max(entry.sequence) FROM task_activity entry
             WHERE entry.task_id = t.id AND entry.kind IN ('assigned', 'unassigned'))
         LEFT JOIN task_routes route ON route.activity_sequence = routed.sequence
           AND route.worker_id = t.assigned_worker_id
         WHERE t.removed_at IS NULL
           AND t.state IN ('ready', 'blocked')
           AND NOT EXISTS (SELECT 1 FROM task_activity started
               WHERE started.task_id = t.id AND started.kind = 'state_changed'
                 AND started.to_state IN ('active', 'review', 'awaiting_release'))
           AND NOT ",
        answered_by_queen_to_holder!("t"),
        " AND NOT ",
        bound_to_holders_session!("t"),
        " AND (SELECT count(*) FROM worker_profiles other
                WHERE other.repository = profile.repository AND ",
        sharer!("other"),
        ") >= 2
         ORDER BY t.position, t.id"
    ))?;
    statement
        .query_map([], |row| {
            Ok(HeldUnstarted {
                task_id: row.get(0)?,
                holder: row.get(1)?,
                holder_name: row.get(2)?,
                repository: row.get(3)?,
                route: row.get(4)?,
                routed_by: row.get(5)?,
                moved_since: row.get(6)?,
                pin_holds: row.get(7)?,
                holder_is: row.get(8)?,
            })
        })?
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// The operator's setting that keeps a worker out of shared work (ADR 0330).
/// Off for every worker already there: each took shared work before.
pub(crate) fn migrate_no_shared_work(
    transaction: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    crate::add_column_once(
        transaction,
        "worker_profiles",
        "no_shared_work",
        "INTEGER NOT NULL DEFAULT 0 CHECK (no_shared_work IN (0, 1))",
        version,
    )
}

/// Gives a task to one worker alone, with the reason on its card and in its
/// history (ADR 0198). Whether a pin holds is its caller's to say, and so is
/// whether it is the operator's choice, which only they change (ADR 0333).
pub(crate) fn pin_within(
    transaction: &rusqlite::Transaction<'_>,
    id: TaskId,
    worker_id: WorkerId,
    actor: &TaskActivityActor,
    reason: &str,
    operators_choice: bool,
) -> Result<(), TaskStoreError> {
    let worker = worker_name(transaction, worker_id)?;
    let sequence = assign_task_within(
        transaction,
        id,
        worker_id,
        actor,
        &format!("Pinned to {worker}: {reason}"),
    )?;
    transaction.execute(
        "INSERT INTO task_routes
             (activity_sequence, task_id, route, worker_id, reason, operators_choice)
         VALUES (?1, ?2, 'pinned', ?3, ?4, ?5)",
        params![
            sequence,
            id.to_string(),
            worker_id.to_string(),
            reason,
            operators_choice
        ],
    )?;
    Ok(())
}

/// Whether a repository's counting workers run more than one kind of
/// provider, so one may lack a tool another has and a pin can be needed
/// (ADR 0200).
fn workers_differ_in_kind(
    connection: &rusqlite::Connection,
    repository: &str,
) -> Result<bool, TaskStoreError> {
    Ok(connection.query_row(
        concat!(
            "SELECT count(DISTINCT profile.provider) > 1 FROM worker_profiles profile
             WHERE profile.repository = ?1 AND ",
            sharer!("profile")
        ),
        [repository],
        |row| row.get(0),
    )?)
}

/// Releases what binds pinned, untouched work to its worker: its queued
/// briefing, its assignment, and anything queued for that worker about it.
/// Unlike `release_holder`, it leaves outcomes queued for anyone else, such as
/// a Blocked report on its way to Queen.
pub(crate) fn release_pinned_holder(
    transaction: &rusqlite::Transaction<'_>,
    id: TaskId,
    holder: &str,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "DELETE FROM task_outcome_deliveries
         WHERE task_id = ?1 AND state = 'queued' AND recipient_worker_id = ?2",
        params![id.to_string(), holder],
    )?;
    transaction.execute(
        "DELETE FROM task_dispatches WHERE assignment_id IN (
             SELECT id FROM task_assignments WHERE task_id = ?1 AND released_at IS NULL
         ) AND state = 'queued'",
        [id.to_string()],
    )?;
    transaction.execute(
        "UPDATE task_assignments SET released_at = unixepoch()
         WHERE task_id = ?1 AND released_at IS NULL",
        [id.to_string()],
    )?;
    Ok(())
}

/// Refuses a move that needs a holder on a Shared task (ADR 0198, Decision 5).
pub(crate) fn ensure_holder_for(
    transaction: &rusqlite::Transaction<'_>,
    id: TaskId,
    target: TaskState,
) -> Result<(), TaskStoreError> {
    if !matches!(
        target,
        TaskState::Active | TaskState::Review | TaskState::AwaitingRelease
    ) {
        return Ok(());
    }
    let shared: Option<bool> = transaction
        .query_row(
            "SELECT shared_repository IS NOT NULL FROM tasks WHERE id = ?1",
            [id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if shared == Some(true) {
        return Err(TaskStoreError::SharedTaskHasNoHolder { to: target });
    }
    Ok(())
}

/// A repository's folder name: the git common directory without its `.git`.
#[must_use]
pub fn repository_label(repository: &str) -> String {
    let path = std::path::Path::new(repository);
    let folder = if path.file_name().is_some_and(|name| name == ".git") {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    folder.file_name().map_or_else(
        || repository.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn valid_pin_reason(reason: &str) -> Result<&str, TaskStoreError> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > MAX_PIN_REASON_CHARS {
        return Err(TaskStoreError::InvalidPinReason);
    }
    Ok(reason)
}

fn worker_name(
    transaction: &rusqlite::Transaction<'_>,
    worker_id: WorkerId,
) -> Result<String, TaskStoreError> {
    transaction
        .query_row(
            "SELECT name FROM worker_profiles WHERE id = ?1",
            [worker_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(TaskStoreError::WorkerNotFound)
}

/// The repository's workers, in the order Swarm offers them work.
pub(crate) fn repository_mark(
    connection: &rusqlite::Connection,
    repository: &str,
) -> Result<SharedTaskMark, TaskStoreError> {
    let mut statement = connection.prepare(concat!(
        "SELECT profile.id, profile.name FROM worker_profiles profile
         WHERE profile.repository = ?1 AND ",
        sharer!("profile"),
        " ORDER BY profile.created_at, profile.id"
    ))?;
    let workers = statement
        .query_map([repository], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(id, name)| {
            Ok(SharedTaskWorker {
                id: parse_worker_id(&id)?,
                name,
            })
        })
        .collect::<Result<Vec<_>, TaskStoreError>>()?;
    Ok(SharedTaskMark {
        repository: repository.to_owned(),
        label: repository_label(repository),
        workers,
    })
}

/// The mark of the worker's repository while it is shared: two or more
/// counting workers work in it. `None` means work routed to this worker is
/// assigned as before, and a pin is not needed (Decisions 3 and 6).
fn shared_repository_mark(
    transaction: &rusqlite::Transaction<'_>,
    worker_id: WorkerId,
) -> Result<Option<SharedTaskMark>, TaskStoreError> {
    let repository: Option<String> = transaction
        .query_row(
            concat!(
                "SELECT profile.repository FROM worker_profiles profile WHERE profile.id = ?1 AND ",
                sharer!("profile")
            ),
            [worker_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    let Some(repository) = repository else {
        return Ok(None);
    };
    let mark = repository_mark(transaction, &repository)?;
    Ok((mark.workers.len() >= 2).then_some(mark))
}

/// Whether nobody has started the task: it is Draft, Ready or Blocked and has
/// never been Active (Decision 6). Started work stays with whoever takes it.
pub(crate) fn untouched(
    transaction: &rusqlite::Transaction<'_>,
    id: TaskId,
) -> Result<bool, TaskStoreError> {
    Ok(transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks t
                 WHERE t.id = ?1 AND t.removed_at IS NULL
                   AND t.state IN ('draft', 'ready', 'blocked')
                   AND NOT EXISTS (SELECT 1 FROM task_activity started
                       WHERE started.task_id = t.id AND started.kind = 'state_changed'
                         AND started.to_state IN ('active', 'review', 'awaiting_release')))",
        [id.to_string()],
        |row| row.get(0),
    )?)
}

/// Releases whatever binds a task to a worker today: its queued briefing and
/// outcome, its assignment, and a review question waiting on its worker.
pub(crate) fn release_holder(
    transaction: &rusqlite::Transaction<'_>,
    id: TaskId,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "DELETE FROM task_outcome_deliveries WHERE task_id = ?1 AND state = 'queued'",
        [id.to_string()],
    )?;
    transaction.execute(
        "DELETE FROM task_dispatches WHERE assignment_id IN (
             SELECT id FROM task_assignments WHERE task_id = ?1 AND released_at IS NULL
         ) AND state = 'queued'",
        [id.to_string()],
    )?;
    transaction.execute(
        "UPDATE task_assignments SET released_at = unixepoch()
         WHERE task_id = ?1 AND released_at IS NULL",
        [id.to_string()],
    )?;
    crate::review_answers::invalidate_pending_request(transaction, id, None)?;
    Ok(())
}

/// Makes a task Shared in `mark`'s repository, in the folder of `worker_id`.
/// `why` leads the history line when something other than an assignment
/// shared it.
pub(crate) fn share_within(
    transaction: &rusqlite::Transaction<'_>,
    id: TaskId,
    worker_id: WorkerId,
    mark: &SharedTaskMark,
    actor: &TaskActivityActor,
    why: &str,
) -> Result<(), TaskStoreError> {
    release_holder(transaction, id)?;
    transaction.execute(
        "UPDATE tasks
         SET assigned_worker_id = NULL, shared_repository = ?2,
             workspace = (SELECT workspace FROM worker_profiles WHERE id = ?3),
             updated_at = unixepoch()
         WHERE id = ?1",
        params![id.to_string(), mark.repository, worker_id.to_string()],
    )?;
    let names = mark
        .workers
        .iter()
        .map(|worker| worker.name.as_str())
        .collect::<Vec<_>>();
    let note = format!(
        "{why}Shared with the workers of {}: {}. Swarm hands it to the first of them to rest with no better-placed work of its own.",
        mark.label,
        names.join(", ")
    );
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, actor_kind, actor_id, note)
         VALUES (?1, 'assigned', ?2, ?3, ?4)",
        params![
            id.to_string(),
            actor.kind.to_string(),
            actor.id.as_deref(),
            note
        ],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(())
}

struct HandOver {
    task_id: TaskId,
    repository: String,
    worker_id: WorkerId,
    worker_name: String,
    /// Whether the worker holds Ready work of its own that this goes before.
    before_its_own: bool,
    /// Whether it goes before a due check.
    before_a_check: bool,
}

/// A live worker of a shared repository that could be handed its next task.
pub(crate) struct FreeWorker {
    pub(crate) id: String,
    name: String,
    /// The place of the best Ready work it holds that could start now.
    own_next: Option<i64>,
    /// The step that work is ranked in.
    own_tier: Option<String>,
    /// Whether it takes shared work. One the operator keeps out of it is free
    /// only for a check that stays with it (ADR 0330).
    takes_shared_work: bool,
}

/// Whether work ranked in this step goes before a due check: somebody put it
/// first, or it is urgent. A check is a minute's read, so work that is only
/// due, or overdue, comes after it (ADR 0324).
fn goes_before_a_check(tier: Option<&str>) -> bool {
    matches!(tier, Some("placed" | "urgent"))
}

impl FreeWorker {
    /// Whether its own next task goes before a due check.
    pub(crate) fn own_goes_first(&self) -> bool {
        goes_before_a_check(self.own_tier.as_deref())
    }

    /// Where its own next task stands, with nothing waiting last of all.
    pub(crate) fn own_place(&self) -> i64 {
        self.own_next.unwrap_or(i64::MAX)
    }

    /// Shared work goes to a worker that takes it, and only before the
    /// worker's own next task, so the ranking decides between the two
    /// (ADR 0265, ADR 0330).
    fn takes(&self, place: i64) -> bool {
        self.takes_shared_work && self.own_next.is_none_or(|own| place < own)
    }
}

/// Whether Ready task `$own` still ranks its worker's own next work, as SQL
/// with `?1` the time and `?5` `ABANDONED_BRIEF_SECONDS`: its brief has not
/// reached the worker over that long ago unstarted. One that has holds up
/// neither the worker's other briefs nor shared work (ADR 0332).
macro_rules! still_its_next {
    ($own:literal) => {
        concat!(
            "NOT EXISTS (SELECT 1 FROM task_assignments given
                 JOIN task_dispatches told ON told.assignment_id = given.id
                 WHERE given.task_id = ",
            $own,
            ".id AND given.released_at IS NULL
                   AND told.state IN ('delivered', 'uncertain')
                   AND told.updated_at + ?5 <= ?1)"
        )
    };
}

/// The resting workers of each shared repository that hold no Active task,
/// have been briefed on none they have yet to start, have no check to read, and
/// are not being stood down. One the operator keeps out of shared work is
/// listed, marked, for a check that stays with it (ADR 0330).
///
/// ⚠️ A BRIEFED TASK IS TAKEN, though it still reads Ready. Handing its worker
/// a second one would brief it twice before it started either. Left unstarted
/// past `ABANDONED_BRIEF_SECONDS`, it is neither taken nor its worker's next
/// work, or a task it set aside would keep all shared work away (ADR 0332).
fn free_workers(
    transaction: &rusqlite::Transaction<'_>,
    now: i64,
    resting: &HashSet<WorkerSessionId>,
) -> Result<HashMap<String, Vec<FreeWorker>>, TaskStoreError> {
    let night_watch = crate::presence::operator_presence_from_connection(transaction, now)?.mode
        == swarm_domain::PresenceMode::NightWatch;
    let approved = ProviderKind::NIGHT_WATCH_APPROVED.map(|provider| provider.to_string());
    let mut statement = transaction.prepare(concat!(
        "SELECT profile.repository, live.session_id, profile.id, profile.name,
                (SELECT min(held.place) FROM ready_places held
                 JOIN tasks own ON own.id = held.task_id
                 WHERE own.assigned_worker_id = profile.id AND own.removed_at IS NULL
                   AND own.state = 'ready' AND ",
        still_its_next!("own"),
        "),
                (SELECT json_extract(held.details, '$.tier') FROM ready_places held
                 JOIN tasks own ON own.id = held.task_id
                 WHERE own.assigned_worker_id = profile.id AND own.removed_at IS NULL
                   AND own.state = 'ready' AND ",
        still_its_next!("own"),
        " ORDER BY held.place LIMIT 1),
                profile.no_shared_work = 0
         FROM worker_profiles profile
         JOIN worker_sessions live ON live.worker_id = profile.id AND live.ended_at IS NULL
         WHERE ",
        sharer!("profile"),
        // A worker being stood down takes no new work (ADR 0295).
        " AND ",
        crate::worker_sleeps::not_put_to_sleep!("profile.id"),
        // One with a check has work in hand (ADR 0324).
        " AND NOT ",
        crate::check_hand_outs::has_a_check!("profile.id"),
        " AND (NOT ?2 OR profile.provider IN (?3, ?4))
           AND NOT EXISTS (SELECT 1 FROM worker_engagements engagement
               WHERE engagement.worker_id = profile.id AND engagement.expires_at > ?1)
           AND NOT EXISTS (SELECT 1 FROM tasks own
               WHERE own.assigned_worker_id = profile.id AND own.removed_at IS NULL
                 AND own.state = 'active')
           AND NOT EXISTS (SELECT 1 FROM tasks own
               JOIN task_assignments held ON held.task_id = own.id AND held.released_at IS NULL
               JOIN task_dispatches brief ON brief.assignment_id = held.id
               WHERE own.assigned_worker_id = profile.id AND own.removed_at IS NULL
                 AND own.state = 'ready'
                 AND brief.state IN ('dispatching', 'delivered', 'uncertain')
                 AND brief.updated_at + ?5 > ?1)
         ORDER BY profile.created_at, profile.id"
    ))?;
    let rows = statement
        .query_map(
            params![
                now,
                night_watch,
                approved[0],
                approved[1],
                crate::task_dispatches::ABANDONED_BRIEF_SECONDS
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    FreeWorker {
                        id: row.get(2)?,
                        name: row.get(3)?,
                        own_next: row.get(4)?,
                        own_tier: row.get(5)?,
                        takes_shared_work: row.get(6)?,
                    },
                ))
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let mut workers: HashMap<String, Vec<FreeWorker>> = HashMap::new();
    for (repository, session_id, worker) in rows {
        let resting_now = WorkerSessionId::from_str(&session_id)
            .is_ok_and(|session_id| resting.contains(&session_id));
        if resting_now {
            workers.entry(repository).or_default().push(worker);
        }
    }
    Ok(workers)
}

/// The next Shared Ready task in ranked order that a free worker of its
/// repository takes before its own work. It goes to the one whose own next
/// task is placed lowest, one with none first, then in profile order, so a
/// worker with nothing to do is not passed over for one that has.
fn next_hand_over(
    transaction: &rusqlite::Transaction<'_>,
    workers: &HashMap<String, Vec<FreeWorker>>,
) -> Result<Option<HandOver>, TaskStoreError> {
    if workers.is_empty() {
        return Ok(None);
    }
    let mut statement = transaction.prepare(concat!(
        "SELECT t.id, t.shared_repository, ",
        crate::ready_order::ready_place!("t"),
        " AS place,
                (SELECT json_extract(ranked.details, '$.tier') FROM ready_places ranked
                 WHERE ranked.task_id = t.id)
         FROM tasks t
         WHERE t.shared_repository IS NOT NULL AND t.assigned_worker_id IS NULL
           AND t.state = 'ready' AND t.removed_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM task_decision_membership membership
               JOIN decision_requests decision ON decision.id = membership.decision_id
               WHERE membership.task_id = t.id AND decision.state = 'pending')
           AND NOT EXISTS (SELECT 1 FROM task_prerequisites p
               LEFT JOIN tasks upstream ON upstream.id = p.prerequisite_id
               WHERE p.task_id = t.id AND (upstream.id IS NULL
                 OR upstream.removed_at IS NOT NULL OR upstream.state != 'completed'))
         ORDER BY place, t.id"
    ))?;
    let tasks = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (task_id, repository, place, tier) in tasks {
        let taker = workers
            .get(&repository)
            .into_iter()
            .flatten()
            .filter(|worker| worker.takes(place))
            .min_by_key(|worker| std::cmp::Reverse(worker.own_place()));
        if let Some(worker) = taker {
            return Ok(Some(HandOver {
                task_id: parse_task_id(&task_id)?,
                worker_id: parse_worker_id(&worker.id)?,
                worker_name: worker.name.clone(),
                before_its_own: worker.own_next.is_some(),
                before_a_check: goes_before_a_check(tier.as_deref()),
                repository,
            }));
        }
    }
    Ok(None)
}

/// Takes the task out of its repository's shared work only where it is still
/// Shared, unassigned, Ready and not removed, then assigns it with its history
/// line. Returns whether it was still there to take.
fn hand_over_within(
    transaction: &rusqlite::Transaction<'_>,
    hand_over: &HandOver,
) -> Result<bool, TaskStoreError> {
    let taken = transaction.execute(
        "UPDATE tasks SET shared_repository = NULL
         WHERE id = ?1 AND shared_repository = ?2 AND assigned_worker_id IS NULL
           AND state = 'ready' AND removed_at IS NULL",
        params![hand_over.task_id.to_string(), hand_over.repository],
    )?;
    if taken != 1 {
        return Ok(false);
    }
    let why_first: String = transaction
        .query_row(
            "SELECT json_extract(details, '$.reason') FROM ready_places WHERE task_id = ?1",
            [hand_over.task_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .map(|reason: String| format!(" It went first: {reason}."))
        .unwrap_or_default();
    let sequence = assign_task_within(
        transaction,
        hand_over.task_id,
        hand_over.worker_id,
        &TaskActivityActor::system(),
        &format!(
            "Swarm handed this shared task to {}, which was resting {}.{why_first}",
            hand_over.worker_name,
            if hand_over.before_its_own {
                "and will start it before its own Ready work"
            } else {
                "with no work of its own"
            }
        ),
    )?;
    transaction.execute(
        "INSERT INTO task_routes (activity_sequence, task_id, route, worker_id, repository)
         VALUES (?1, ?2, 'handed_over', ?3, ?4)",
        params![
            sequence,
            hand_over.task_id.to_string(),
            hand_over.worker_id.to_string(),
            hand_over.repository
        ],
    )?;
    Ok(true)
}

pub(crate) fn parse_task_id(value: &str) -> Result<TaskId, TaskStoreError> {
    TaskId::from_str(value)
        .map_err(|_| TaskStoreError::IntegrityFailure("a stored task id is invalid".into()))
}

pub(crate) fn parse_worker_id(value: &str) -> Result<WorkerId, TaskStoreError> {
    WorkerId::from_str(value)
        .map_err(|_| TaskStoreError::IntegrityFailure("a stored worker id is invalid".into()))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::{Arc, Barrier};

    use swarm_domain::{
        NextMoveOwner, ProviderKind, TaskActivityActor, TaskState, WorkerSessionId,
    };

    use super::TaskRouting;
    use crate::{TaskStore, TaskStoreError};

    const REPOSITORY: &str = "/projects/petal/.git";

    struct Family {
        queen: TaskActivityActor,
        first: swarm_domain::WorkerProfile,
        second: swarm_domain::WorkerProfile,
    }

    fn family(store: &TaskStore) -> Family {
        family_of(store, ProviderKind::ClaudeCode)
    }

    /// Two workers in one repository, the second running `second_kind`.
    fn family_of(store: &TaskStore, second_kind: ProviderKind) -> Family {
        let queen = store.ensure_queen("/projects/hive").unwrap();
        let first = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/projects/petal",
                false,
                1,
            )
            .unwrap();
        let second = store
            .create_worker("Petal 2", second_kind, "/projects/petal-2", false, 2)
            .unwrap();
        for worker in [&first, &second] {
            store
                .set_worker_repository(worker.id, Some(REPOSITORY))
                .unwrap();
        }
        Family {
            queen: TaskActivityActor::worker(queen.id),
            first,
            second,
        }
    }

    fn live(store: &TaskStore, worker: &swarm_domain::WorkerProfile) -> WorkerSessionId {
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        session
    }

    fn ready_task(store: &TaskStore, title: &str) -> swarm_domain::Task {
        let task = store.create_task(title, "/projects/petal").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap()
    }

    fn shared_repository(store: &TaskStore, task: swarm_domain::TaskId) -> Option<String> {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT shared_repository FROM tasks WHERE id = ?1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn last_note(store: &TaskStore, task: swarm_domain::TaskId) -> String {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 ORDER BY sequence DESC LIMIT 1",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn queued_briefings(store: &TaskStore, task: swarm_domain::TaskId) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM task_dispatches WHERE task_id = ?1 AND state = 'queued'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// A Ready task Queen pins to the second worker, where a pin holds.
    fn pinned_by_queen(store: &TaskStore, family: &Family, title: &str) -> swarm_domain::Task {
        let task = ready_task(store, title);
        let (_, routing) = store
            .route_task_as(
                task.id,
                family.second.id,
                Some("its browser"),
                &family.queen,
            )
            .unwrap();
        assert!(matches!(routing, TaskRouting::Pinned { .. }), "{routing:?}");
        task
    }

    /// Blocks a task until two days from now, a date wait inside the range a
    /// wait may name.
    fn park_for_two_days(store: &TaskStore, task: swarm_domain::TaskId) {
        let in_two_days: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', unixepoch() + 172800, 'unixepoch')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                &format!("Blocked until: {in_two_days}\nParked for the season."),
            )
            .unwrap();
    }

    fn date_waits(store: &TaskStore, task: swarm_domain::TaskId) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM task_waits WHERE task_id = ?1 AND kind = 'date'
                   AND resume_at > unixepoch()",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    #[test]
    fn assigning_into_a_shared_repository_shares_the_task() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        live(&store, &family.first);
        let task = ready_task(&store, "Untouched work");

        let roster = store.shared_repositories().unwrap();
        assert_eq!(roster.len(), 2, "both workers, and not Queen");
        assert_eq!(roster[&family.second.id].label, "petal");
        let (routed, routing) = store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();

        let TaskRouting::Shared {
            mark,
            declined_pin: false,
        } = routing
        else {
            panic!("a repository with two workers shares its work: {routing:?}");
        };
        assert_eq!(mark.label, "petal");
        assert_eq!(
            mark.workers
                .iter()
                .map(|worker| worker.id)
                .collect::<Vec<_>>(),
            vec![family.first.id, family.second.id]
        );
        assert_eq!(routed.assigned_worker_id, None);
        assert_eq!(routed.state, TaskState::Ready);
        assert_eq!(
            shared_repository(&store, task.id).as_deref(),
            Some(REPOSITORY)
        );
        assert_eq!(
            queued_briefings(&store, task.id),
            0,
            "nobody is briefed yet"
        );
        assert!(
            last_note(&store, task.id)
                .starts_with("Shared with the workers of petal: Petal, Petal 2.")
        );
        assert_eq!(
            routed.next_move_owner,
            swarm_domain::NextMoveOwner::Worker,
            "a Shared task's next move is its repository's"
        );
        let marks = store.task_route_marks().unwrap();
        assert_eq!(marks.shared.get(&task.id), Some(&mark));
    }

    #[test]
    fn a_repository_with_one_worker_assigns_as_today() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        store.set_worker_repository(family.second.id, None).unwrap();
        let task = ready_task(&store, "Only one worker here");

        let (routed, routing) = store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();

        assert_eq!(routing, TaskRouting::Assigned);
        assert_eq!(routed.assigned_worker_id, Some(family.first.id));
        assert_eq!(shared_repository(&store, task.id), None);
        let (_, pinned) = store
            .route_task_as(task.id, family.first.id, Some("its browser"), &family.queen)
            .unwrap();
        assert_eq!(pinned, TaskRouting::Assigned, "nobody to pin it away from");
        assert!(store.task_route_marks().unwrap().pins.is_empty());
    }

    /// Where the repository's workers are not all one kind, one may lack a
    /// tool another has, so Queen's pin holds (ADR 0198 Decision 8, ADR 0200).
    #[test]
    fn a_pin_goes_to_the_named_worker_alone_with_its_reason() {
        let store = TaskStore::in_memory().unwrap();
        let family = family_of(&store, ProviderKind::Codex);
        let task = ready_task(&store, "Needs a browser");

        let (routed, routing) = store
            .route_task_as(
                task.id,
                family.first.id,
                Some("  needs Claude in Chrome  "),
                &family.queen,
            )
            .unwrap();

        assert_eq!(
            routing,
            TaskRouting::Pinned {
                reason: "needs Claude in Chrome".into()
            }
        );
        assert_eq!(routed.assigned_worker_id, Some(family.first.id));
        assert_eq!(shared_repository(&store, task.id), None);
        assert_eq!(
            last_note(&store, task.id),
            "Pinned to Petal: needs Claude in Chrome"
        );
        let pin = store
            .task_route_marks()
            .unwrap()
            .pins
            .remove(&task.id)
            .unwrap();
        assert_eq!(pin.worker_id, family.first.id);
        assert_eq!(pin.reason, "needs Claude in Chrome");
        assert!(matches!(
            store.route_task_as(task.id, family.first.id, Some("   "), &family.queen),
            Err(TaskStoreError::InvalidPinReason)
        ));
    }

    /// ADR 0200: where every worker of the repository is the same kind, none
    /// can lack what a pin would be for, so Queen's pin is declined and the
    /// untouched task is shared, saying so. Started work still goes to the
    /// worker she names.
    #[test]
    fn queen_cannot_pin_untouched_work_when_every_worker_is_one_kind() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Worker 2 runs these");

        let (routed, routing) = store
            .route_task_as(
                task.id,
                family.second.id,
                Some("Worker 2 runs these"),
                &family.queen,
            )
            .unwrap();

        let TaskRouting::Shared {
            mark,
            declined_pin: true,
        } = routing
        else {
            panic!("a pin among workers of one kind is declined: {routing:?}");
        };
        assert_eq!(mark.label, "petal");
        assert_eq!(routed.assigned_worker_id, None);
        assert_eq!(
            shared_repository(&store, task.id).as_deref(),
            Some(REPOSITORY)
        );
        assert!(store.task_route_marks().unwrap().pins.is_empty());

        let started = ready_task(&store, "Already begun");
        store
            .assign_task_to_worker(started.id, family.first.id)
            .unwrap();
        store
            .transition_task(started.id, TaskState::Active)
            .unwrap();
        store
            .transition_task(started.id, TaskState::Blocked)
            .unwrap();
        let (routed, routing) = store
            .route_task_as(
                started.id,
                family.second.id,
                Some("takes it over"),
                &family.queen,
            )
            .unwrap();
        assert_eq!(routing, TaskRouting::Assigned, "started work is not shared");
        assert_eq!(routed.assigned_worker_id, Some(family.second.id));
    }

    /// The operator's own choice of worker on the board still pins, whatever
    /// kind its siblings are (ADR 0198 Decision 7, kept by ADR 0200).
    #[test]
    fn the_operators_choice_of_worker_still_pins() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Chosen on the board");

        let (routed, routing) = store
            .route_task_as(
                task.id,
                family.second.id,
                Some("chosen by the operator"),
                &TaskActivityActor::operator(),
            )
            .unwrap();

        assert_eq!(
            routing,
            TaskRouting::Pinned {
                reason: "chosen by the operator".into()
            }
        );
        assert_eq!(routed.assigned_worker_id, Some(family.second.id));
        let first = live(&store, &family.first);
        let pass = store
            .settle_shared_work(1, &HashSet::from([first]))
            .unwrap();
        assert!(pass.returned.is_empty(), "the operator's pin stays");
        assert_eq!(
            store.get_task(task.id).unwrap().assigned_worker_id,
            Some(family.second.id)
        );
    }

    /// ADR 0200: untouched work Queen pinned while the repository's workers
    /// differed in kind returns to Shared once they are all one kind, Ready
    /// and Blocked alike, and the Blocked one keeps its wait. The operator's
    /// pin and started work stay. The freed worker can then be handed work.
    #[test]
    fn queens_pins_on_untouched_work_return_once_every_worker_is_one_kind() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let other_kind = store
            .create_worker(
                "Petal Codex",
                ProviderKind::Codex,
                "/projects/petal-3",
                false,
                3,
            )
            .unwrap();
        store
            .set_worker_repository(other_kind.id, Some(REPOSITORY))
            .unwrap();
        let pin = |title: &str| pinned_by_queen(&store, &family, title);
        let ready = pin("Pinned and waiting");
        let parked = pin("Pinned and parked");
        park_for_two_days(&store, parked.id);
        assert_eq!(
            date_waits(&store, parked.id),
            1,
            "the parked task carries its wait"
        );
        let begun = pin("Pinned and begun");
        store.transition_task(begun.id, TaskState::Active).unwrap();
        store.transition_task(begun.id, TaskState::Blocked).unwrap();
        let chosen = ready_task(&store, "The operator's pick");
        store
            .route_task_as(
                chosen.id,
                family.second.id,
                Some("chosen by the operator"),
                &TaskActivityActor::operator(),
            )
            .unwrap();

        let unchanged = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert!(
            unchanged.returned.is_empty(),
            "a pin holds while the workers differ in kind"
        );

        store.archive_worker_profile(other_kind.id).unwrap();
        let first = live(&store, &family.first);
        let pass = store
            .settle_shared_work(1, &HashSet::from([first]))
            .unwrap();

        assert_eq!(pass.returned, vec![ready.id, parked.id]);
        let returned_note = "Returned to the shared work of petal: untouched work is no longer \
                             pinned to Petal 2. Every worker of petal is the same kind, so any \
                             of them can take it (ADR 0200).";
        let back = store.get_task(parked.id).unwrap();
        assert_eq!(back.assigned_worker_id, None);
        assert_eq!(back.state, TaskState::Blocked);
        assert_eq!(
            shared_repository(&store, parked.id).as_deref(),
            Some(REPOSITORY)
        );
        assert_eq!(last_note(&store, parked.id), returned_note);
        let history = store.list_task_activity(ready.id, 20).unwrap().events;
        assert!(
            history.iter().any(|entry| entry.note == returned_note),
            "the Ready one returned first: {history:?}"
        );
        assert_eq!(
            date_waits(&store, parked.id),
            1,
            "the Blocked one keeps its wait"
        );
        for task in [begun.id, chosen.id] {
            assert_eq!(
                store.get_task(task).unwrap().assigned_worker_id,
                Some(family.second.id)
            );
        }
        assert_eq!(
            pass.handed_over,
            vec![(ready.id, family.first.id)],
            "the returned Ready task goes to the resting worker in the same pass"
        );
        assert_eq!(
            store.get_task(ready.id).unwrap().assigned_worker_id,
            Some(family.first.id)
        );
    }

    #[test]
    fn started_work_is_assigned_as_today() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Already begun");
        store
            .assign_task_to_worker(task.id, family.first.id)
            .unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        store.transition_task(task.id, TaskState::Blocked).unwrap();

        let (routed, routing) = store
            .route_task_as(task.id, family.second.id, None, &family.queen)
            .unwrap();

        assert_eq!(
            routing,
            TaskRouting::Assigned,
            "started work is not untouched"
        );
        assert_eq!(routed.assigned_worker_id, Some(family.second.id));
    }

    #[test]
    fn a_shared_task_cannot_start_review_or_release_without_a_holder() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Nobody holds this");
        store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();

        assert!(matches!(
            store.transition_task(task.id, TaskState::Active),
            Err(TaskStoreError::SharedTaskHasNoHolder {
                to: TaskState::Active
            })
        ));
        // Blocked and back stays Shared; abandoning takes it out.
        store.transition_task(task.id, TaskState::Blocked).unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        assert_eq!(
            shared_repository(&store, task.id).as_deref(),
            Some(REPOSITORY)
        );
        store
            .transition_task(task.id, TaskState::Abandoned)
            .unwrap();
        assert_eq!(shared_repository(&store, task.id), None);
    }

    #[test]
    fn any_path_that_gives_a_shared_task_a_holder_takes_it_out_of_shared_work() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Assigned the old way");
        store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();

        store
            .assign_task_to_worker(task.id, family.second.id)
            .unwrap();

        assert_eq!(shared_repository(&store, task.id), None);
        let refused = store.connection().unwrap().execute(
            "UPDATE tasks SET shared_repository = ?2 WHERE id = ?1",
            rusqlite::params![task.id.to_string(), REPOSITORY],
        );
        assert!(refused.is_err(), "a task with a holder cannot be Shared");
    }

    /// A task shared with one repository's workers whose workspace is then
    /// corrected to another repository leaves the first's shared work in the
    /// same transaction. The next pass hands it to no worker of the first and
    /// routes it by its new workspace, here to that repository's one worker.
    #[test]
    fn a_new_workspace_takes_a_task_out_of_its_old_repositorys_shared_work() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let resting = HashSet::from([live(&store, &family.first), live(&store, &family.second)]);
        let orchard = store
            .create_worker(
                "Orchard",
                ProviderKind::ClaudeCode,
                "/projects/orchard",
                false,
                3,
            )
            .unwrap();
        store
            .set_worker_repository(orchard.id, Some("/projects/orchard/.git"))
            .unwrap();
        let shared = |title: &str| {
            let task = ready_task(&store, title);
            store
                .route_task_as(task.id, family.first.id, None, &family.queen)
                .unwrap();
            assert_eq!(
                shared_repository(&store, task.id).as_deref(),
                Some(REPOSITORY)
            );
            task.id
        };
        let (corrected, edited, kept) = (
            shared("Look at the orchard page"),
            shared("Fix the orchard form"),
            shared("Fix the petal form"),
        );

        store
            .correct_task_workspace(
                corrected,
                "/projects/orchard",
                "The page is the orchard's.",
                &family.queen,
            )
            .unwrap();
        assert_eq!(shared_repository(&store, corrected), None);
        assert_eq!(
            last_note(&store, corrected),
            "Workspace corrected from /projects/petal to /projects/orchard. The page is the \
             orchard's. It is no longer shared with the workers of petal, and Swarm routes it \
             by its new workspace."
        );
        let edit = |workspace: &str| swarm_domain::TaskDetailsUpdate {
            workspace: Some(workspace.to_owned()),
            ..swarm_domain::TaskDetailsUpdate::default()
        };
        store
            .update_task_details(edited, &edit("/projects/orchard"))
            .unwrap();
        assert_eq!(shared_repository(&store, edited), None, "an edit, too");
        store
            .update_task_details(kept, &edit("/projects/petal"))
            .unwrap();
        assert_eq!(
            shared_repository(&store, kept).as_deref(),
            Some(REPOSITORY),
            "the same workspace keeps it shared"
        );

        let pass = store.settle_shared_work(1, &resting).unwrap();
        for moved in [corrected, edited] {
            assert_eq!(
                store.get_task(moved).unwrap().assigned_worker_id,
                Some(orchard.id),
                "routed by its new workspace"
            );
            assert!(
                pass.handed_over.iter().all(|(task, _)| *task != moved),
                "no worker of its old repository is handed it"
            );
        }
    }

    #[test]
    fn swarm_hands_shared_ready_work_to_resting_workers_one_each_in_board_order() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let second = live(&store, &family.second);
        let tasks = ["One", "Two", "Three"].map(|title| {
            let task = ready_task(&store, title);
            store
                .route_task_as(task.id, family.first.id, None, &family.queen)
                .unwrap();
            task
        });

        let nobody_resting = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert_eq!(
            nobody_resting.handed_over,
            Vec::new(),
            "only a resting worker is handed work"
        );

        let pass = store
            .settle_shared_work(1, &HashSet::from([first, second]))
            .unwrap();

        assert_eq!(
            pass.handed_over,
            vec![
                (tasks[0].id, family.first.id),
                (tasks[1].id, family.second.id)
            ],
            "board order, profile order, one task per worker"
        );
        assert_eq!(
            store.get_task(tasks[0].id).unwrap().assigned_worker_id,
            Some(family.first.id)
        );
        assert_eq!(
            queued_briefings(&store, tasks[0].id),
            1,
            "the hand-over queues its briefing"
        );
        assert_eq!(
            last_note(&store, tasks[1].id),
            "Swarm handed this shared task to Petal 2, which was resting with no work of its own. \
             It went first: normal priority."
        );
        assert_eq!(
            shared_repository(&store, tasks[2].id).as_deref(),
            Some(REPOSITORY)
        );

        let again = store
            .settle_shared_work(1, &HashSet::from([first, second]))
            .unwrap();
        assert_eq!(
            again.handed_over,
            Vec::new(),
            "a worker holding Ready work takes no more"
        );
    }

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn ready_at(store: &TaskStore, title: &str, priority: &str) -> swarm_domain::Task {
        let task = ready_task(store, title);
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET priority = ?2 WHERE id = ?1",
                rusqlite::params![task.id.to_string(), priority],
            )
            .unwrap();
        task
    }

    /// A Ready task `worker` holds itself, beside its repository's shared work:
    /// the operator chose it, so it stays though nobody has started it.
    fn own_task(
        store: &TaskStore,
        worker: &swarm_domain::WorkerProfile,
        title: &str,
        priority: &str,
    ) -> swarm_domain::Task {
        let task = ready_at(store, title, priority);
        store
            .assign_task_to_worker_as(task.id, worker.id, &TaskActivityActor::operator())
            .unwrap();
        task
    }

    fn shared_task(
        store: &TaskStore,
        family: &Family,
        title: &str,
        priority: &str,
    ) -> swarm_domain::Task {
        let task = ready_at(store, title, priority);
        let (_, routing) = store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();
        assert!(matches!(routing, TaskRouting::Shared { .. }), "{routing:?}");
        task
    }

    /// ADR 0265. Workers blocked their own Ready work only so that a better
    /// task could reach them, because holding any kept all shared work away.
    #[test]
    fn better_placed_shared_work_goes_before_a_resting_workers_own() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let own = own_task(&store, &family.first, "Can wait", "low");
        let worse = shared_task(&store, &family, "Later", "low");
        let better = shared_task(&store, &family, "Matters", "high");
        let now = now(&store);
        let resting = HashSet::from([first]);

        let pass = store.settle_shared_work(now, &resting).unwrap();

        assert_eq!(
            pass.handed_over,
            vec![(better.id, family.first.id)],
            "the better one, and not the one its own work goes before"
        );
        assert_eq!(
            last_note(&store, better.id),
            "Swarm handed this shared task to Petal, which was resting and will start it before \
             its own Ready work. It went first: high priority."
        );
        assert_eq!(
            shared_repository(&store, worse.id).as_deref(),
            Some(REPOSITORY)
        );
        let briefed = store.claim_task_dispatches(now, &HashSet::new()).unwrap();
        assert_eq!(
            briefed
                .iter()
                .map(|brief| brief.task_id)
                .collect::<Vec<_>>(),
            vec![better.id],
            "one briefing, for the better task; {} waits its turn",
            own.title
        );
    }

    #[test]
    fn a_worker_with_nothing_of_its_own_takes_shared_work_before_one_that_has() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let second = live(&store, &family.second);
        own_task(&store, &family.first, "Can wait", "low");
        let only = shared_task(&store, &family, "Matters", "high");
        let now = now(&store);

        let pass = store
            .settle_shared_work(now, &HashSet::from([first, second]))
            .unwrap();

        assert_eq!(
            pass.handed_over,
            vec![(only.id, family.second.id)],
            "both then have work: the first its own, the second this"
        );
    }

    /// A briefed task still reads Ready until its worker starts it.
    #[test]
    fn a_worker_briefed_on_its_own_work_is_not_handed_a_second_task() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        own_task(&store, &family.first, "Just briefed", "low");
        let now = now(&store);
        let briefed = store.claim_task_dispatches(now, &HashSet::new()).unwrap();
        assert_eq!(briefed.len(), 1);
        let better = shared_task(&store, &family, "Matters", "high");
        let resting = HashSet::from([first]);

        let claimed = store.settle_shared_work(now, &resting).unwrap();
        assert_eq!(
            claimed.handed_over,
            Vec::new(),
            "its briefing is on the way"
        );
        assert!(
            store
                .complete_task_dispatch(&briefed[0].assignment_id, briefed[0].generation, now)
                .unwrap()
        );
        let delivered = store.settle_shared_work(now + 60, &resting).unwrap();
        assert_eq!(delivered.handed_over, Vec::new(), "and has arrived");

        // Never started, it stops holding the worker as it stops holding the
        // rest of that worker's queue.
        let given_up = store
            .settle_shared_work(
                now + crate::task_dispatches::ABANDONED_BRIEF_SECONDS,
                &resting,
            )
            .unwrap();
        assert_eq!(given_up.handed_over, vec![(better.id, family.first.id)]);
    }

    /// ADR 0332. A worker set its fix aside behind Queen's pull request order
    /// and rested, briefed on it again, for 72 minutes while shared work
    /// waited: the fix still ranked first, so none of it went to the worker.
    #[test]
    fn work_set_aside_and_left_unstarted_stops_keeping_shared_work_away() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let resting = HashSet::from([first]);
        let aside = own_task(&store, &family.first, "Check webhook addresses", "high");
        let deliver = |at: i64| {
            for brief in store.claim_task_dispatches(at, &HashSet::new()).unwrap() {
                assert!(
                    store
                        .complete_task_dispatch(&brief.assignment_id, brief.generation, at)
                        .unwrap()
                );
            }
        };
        let now = now(&store);
        deliver(now);
        for (to, note) in [
            (TaskState::Active, "Starting"),
            (TaskState::Ready, "Queen's pull request order goes first."),
        ] {
            store
                .transition_worker_task(aside.id, to, note, first)
                .unwrap();
        }
        deliver(now);
        let given_up = now + crate::task_dispatches::ABANDONED_BRIEF_SECONDS;

        let alone = store.settle_shared_work(given_up, &resting).unwrap();
        assert_eq!(alone.handed_over, Vec::new(), "nothing shared waits");

        let shared = shared_task(&store, &family, "Cache the route list", "normal");
        let pass = store.settle_shared_work(given_up + 1, &resting).unwrap();
        assert_eq!(
            pass.handed_over,
            vec![(shared.id, family.first.id)],
            "the fix ranks first, but its worker left it unstarted"
        );
        let kept = store.get_task(aside.id).unwrap();
        assert_eq!(kept.state, TaskState::Ready, "it is still set aside");
        assert_eq!(kept.assigned_worker_id, Some(family.first.id), "and theirs");
    }

    /// ADR 0287. The operator: "A task should come from the shared list and be
    /// assigned to the worker and set as active."
    #[test]
    fn a_delivered_hand_over_starts_active_and_its_worker_need_not_move_it() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let task = shared_task(&store, &family, "Matters", "normal");
        let now = now(&store);
        let pass = store
            .settle_shared_work(now, &HashSet::from([first]))
            .unwrap();
        assert_eq!(pass.handed_over, vec![(task.id, family.first.id)]);
        let briefed = store.claim_task_dispatches(now, &HashSet::new()).unwrap();
        assert_eq!(briefed.len(), 1);
        assert!(
            briefed[0].starts_on_delivery,
            "the brief says Swarm starts it"
        );
        assert_eq!(
            store.get_task(task.id).unwrap().state,
            TaskState::Ready,
            "nothing starts before the brief lands"
        );

        assert!(
            store
                .complete_task_dispatch(&briefed[0].assignment_id, briefed[0].generation, now)
                .unwrap()
        );
        let started = store
            .start_delivered_hand_over(&briefed[0].assignment_id, briefed[0].generation)
            .unwrap();

        assert_eq!(started, super::DeliveryStart::Started(task.id));
        let after = store.get_task(task.id).unwrap();
        assert_eq!(after.state, TaskState::Active);
        assert_eq!(after.assigned_worker_id, Some(family.first.id));
        assert_eq!(
            last_note(&store, task.id),
            "Swarm started this when its brief reached Petal, which it had handed this shared \
             task to (ADR 0287)."
        );
        assert_eq!(
            store
                .start_delivered_hand_over(&briefed[0].assignment_id, briefed[0].generation)
                .unwrap(),
            super::DeliveryStart::Ineligible,
            "a second confirmation starts nothing again"
        );
        let repeated = store
            .transition_task(task.id, TaskState::Active)
            .unwrap_err();
        assert!(
            matches!(repeated, TaskStoreError::StartedOnDelivery { .. }),
            "{repeated}"
        );
        assert!(
            repeated.to_string().contains("Nothing is wrong"),
            "{repeated}"
        );
        store
            .settle_shared_work(now + 3_600, &HashSet::from([first]))
            .unwrap();
        assert_eq!(
            store.get_task(task.id).unwrap().assigned_worker_id,
            Some(family.first.id),
            "started work never goes back to the shared work"
        );
    }

    #[test]
    fn a_hand_over_whose_brief_did_not_land_stays_ready() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let second = live(&store, &family.second);
        let rejected = shared_task(&store, &family, "Rejected", "high");
        let unsure = shared_task(&store, &family, "Unsure", "normal");
        let now = now(&store);
        let pass = store
            .settle_shared_work(now, &HashSet::from([first, second]))
            .unwrap();
        assert_eq!(pass.handed_over.len(), 2);
        let briefed = store.claim_task_dispatches(now, &HashSet::new()).unwrap();
        assert_eq!(briefed.len(), 2);

        for brief in &briefed {
            let failure = if brief.task_id == rejected.id {
                crate::TaskDispatchFailure::Retryable
            } else {
                crate::TaskDispatchFailure::Uncertain
            };
            assert!(
                store
                    .fail_task_dispatch(&brief.assignment_id, brief.generation, now, failure)
                    .unwrap()
            );
            assert_eq!(
                store
                    .start_delivered_hand_over(&brief.assignment_id, brief.generation)
                    .unwrap(),
                super::DeliveryStart::Ineligible,
                "{failure:?} starts nothing"
            );
        }
        for task in [rejected.id, unsure.id] {
            assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);
        }
    }

    #[test]
    fn a_brief_for_work_given_to_one_worker_starts_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        live(&store, &family.first);
        let task = own_task(&store, &family.first, "Chosen", "normal");
        let now = now(&store);
        let briefed = store.claim_task_dispatches(now, &HashSet::new()).unwrap();
        assert_eq!(briefed.len(), 1);
        assert!(!briefed[0].starts_on_delivery);
        assert!(
            store
                .complete_task_dispatch(&briefed[0].assignment_id, briefed[0].generation, now)
                .unwrap()
        );

        assert_eq!(
            store
                .start_delivered_hand_over(&briefed[0].assignment_id, briefed[0].generation)
                .unwrap(),
            super::DeliveryStart::Ineligible
        );
        assert_eq!(store.get_task(task.id).unwrap().state, TaskState::Ready);
    }

    #[test]
    fn a_hand_over_its_worker_cannot_start_stays_ready_and_says_why() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let task = shared_task(&store, &family, "Matters", "normal");
        let now = now(&store);
        store
            .settle_shared_work(now, &HashSet::from([first]))
            .unwrap();
        let briefed = store.claim_task_dispatches(now, &HashSet::new()).unwrap();
        let other = own_task(&store, &family.first, "Started meanwhile", "low");
        store.transition_task(other.id, TaskState::Active).unwrap();
        assert!(
            store
                .complete_task_dispatch(&briefed[0].assignment_id, briefed[0].generation, now)
                .unwrap()
        );

        let refused = store
            .start_delivered_hand_over(&briefed[0].assignment_id, briefed[0].generation)
            .unwrap();

        let super::DeliveryStart::Refused { task_id, reason } = refused else {
            panic!("expected a refusal, got {refused:?}");
        };
        assert_eq!(task_id, task.id);
        assert!(reason.contains("Started meanwhile"), "{reason}");
        assert_eq!(store.get_task(task.id).unwrap().state, TaskState::Ready);
    }

    #[test]
    fn own_work_that_cannot_start_does_not_keep_shared_work_away() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let held = own_task(&store, &family.first, "Needs the other", "high");
        let upstream = store.create_task("Not done", "/projects/petal").unwrap();
        store
            .add_task_prerequisite(
                held.id,
                upstream.id,
                "The column it adds",
                &TaskActivityActor::operator(),
                1,
            )
            .unwrap();
        let low = shared_task(&store, &family, "Can start", "low");
        let now = now(&store);

        let pass = store
            .settle_shared_work(now, &HashSet::from([first]))
            .unwrap();

        assert_eq!(pass.handed_over, vec![(low.id, family.first.id)]);
    }

    #[test]
    fn an_engaged_or_active_worker_is_not_handed_shared_work() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let second = live(&store, &family.second);
        let own = ready_task(&store, "Its own, started");
        store
            .assign_task_to_worker(own.id, family.first.id)
            .unwrap();
        store.transition_task(own.id, TaskState::Active).unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO worker_engagements
                     (worker_id, session_id, engaged_at, renewed_at, expires_at)
                 VALUES (?1, ?2, 0, 0, 100)",
                rusqlite::params![family.second.id.to_string(), second.to_string()],
            )
            .unwrap();
        let task = ready_task(&store, "Waiting");
        store
            .route_task_as(task.id, family.second.id, None, &family.queen)
            .unwrap();

        let held = store
            .settle_shared_work(50, &HashSet::from([first, second]))
            .unwrap();
        assert_eq!(held.handed_over, Vec::new());

        let after_engagement = store
            .settle_shared_work(101, &HashSet::from([first, second]))
            .unwrap();
        assert_eq!(
            after_engagement.handed_over,
            vec![(task.id, family.second.id)]
        );
    }

    /// Work that waits is blocked, and its worker is handed shared work at once
    /// (ADR 0286). Held Active while it waited, it kept the worker from all of
    /// it: on 2026-12-12 one sat idle beside 23 startable shared tasks.
    #[test]
    fn a_worker_whose_waiting_work_is_blocked_is_handed_shared_work() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let waiting = ready_task(&store, "Its own, waiting on another team's purge");
        store
            .assign_task_to_worker(waiting.id, family.first.id)
            .unwrap();
        store
            .transition_task(waiting.id, TaskState::Active)
            .unwrap();
        let shared = ready_task(&store, "Shared, ready to start");
        store
            .route_task_as(shared.id, family.second.id, None, &family.queen)
            .unwrap();

        let while_active = store
            .settle_shared_work(50, &HashSet::from([first]))
            .unwrap();
        assert_eq!(while_active.handed_over, Vec::new());

        let now: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        store
            .transition_task_with_note(
                waiting.id,
                TaskState::Blocked,
                &format!(
                    "Waiting on: the public site's edge purge\nNeeds: the purge to finish\nRecheck: {}",
                    swarm_domain::format_rfc3339_seconds(now + 7_200)
                ),
            )
            .unwrap();
        let once_blocked = store
            .settle_shared_work(51, &HashSet::from([first]))
            .unwrap();
        assert_eq!(once_blocked.handed_over, vec![(shared.id, family.first.id)]);
    }

    #[test]
    fn two_hive_processes_cannot_hand_one_task_to_two_workers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hive.db");
        let store = TaskStore::open(&path).unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let second = live(&store, &family.second);
        let rival = Arc::new(TaskStore::open(&path).unwrap());
        let store = Arc::new(store);

        for round in 0..24 {
            let task = ready_task(&store, &format!("Contested {round}"));
            store
                .route_task_as(task.id, family.first.id, None, &family.queen)
                .unwrap();
            // Each process sees a different worker resting, so each would
            // hand the task to its own if the other did not take it first.
            let barrier = Arc::new(Barrier::new(2));
            let passes = [(Arc::clone(&store), first), (Arc::clone(&rival), second)].map(
                |(store, session)| {
                    let barrier = Arc::clone(&barrier);
                    std::thread::spawn(move || {
                        barrier.wait();
                        store
                            .settle_shared_work(1, &HashSet::from([session]))
                            .unwrap()
                    })
                },
            );
            let handed: Vec<_> = passes
                .into_iter()
                .flat_map(|pass| pass.join().unwrap().handed_over)
                .collect();

            assert_eq!(
                handed.len(),
                1,
                "round {round}: exactly one process takes the task"
            );
            let holder = store.get_task(task.id).unwrap().assigned_worker_id;
            assert_eq!(holder, Some(handed[0].1));
            assert_eq!(
                queued_briefings(&store, task.id),
                1,
                "round {round}: one briefing"
            );
            assert_eq!(shared_repository(&store, task.id), None);
            // Free the worker for the next round.
            store
                .transition_task(task.id, TaskState::Abandoned)
                .unwrap();
        }
    }

    #[test]
    fn a_task_returns_to_shared_when_its_worker_stopped_before_starting_it() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let task = ready_task(&store, "Handed over, never begun");
        store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();
        store
            .settle_shared_work(1, &HashSet::from([first]))
            .unwrap();
        assert_eq!(
            store.get_task(task.id).unwrap().assigned_worker_id,
            Some(family.first.id)
        );

        store.release_worker_session(first).unwrap();
        let second = live(&store, &family.second);
        let pass = store
            .settle_shared_work(1, &HashSet::from([second]))
            .unwrap();

        assert_eq!(pass.returned, vec![task.id]);
        assert_eq!(
            pass.handed_over,
            vec![(task.id, family.second.id)],
            "the returned task goes to the worker that is resting"
        );
        let history = store.list_task_activity(task.id, 20).unwrap().events;
        assert!(history.iter().any(|entry| entry.note
            == "Returned to the shared work of petal: Petal stopped before starting it."));
    }

    #[test]
    fn started_or_pinned_work_never_returns_to_shared() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let started = ready_task(&store, "Handed over and begun");
        store
            .route_task_as(started.id, family.first.id, None, &family.queen)
            .unwrap();
        store
            .settle_shared_work(1, &HashSet::from([first]))
            .unwrap();
        store
            .transition_task(started.id, TaskState::Active)
            .unwrap();
        store
            .transition_task(started.id, TaskState::Blocked)
            .unwrap();
        store.transition_task(started.id, TaskState::Ready).unwrap();
        let pinned = ready_task(&store, "Pinned");
        store
            .route_task_as(
                pinned.id,
                family.first.id,
                Some("chosen by the operator"),
                &TaskActivityActor::operator(),
            )
            .unwrap();

        store.release_worker_session(first).unwrap();
        live(&store, &family.second);
        let pass = store.settle_shared_work(1, &HashSet::new()).unwrap();

        assert_eq!(pass.returned, Vec::new());
        for task in [started.id, pinned.id] {
            assert_eq!(
                store.get_task(task).unwrap().assigned_worker_id,
                Some(family.first.id)
            );
            assert_eq!(shared_repository(&store, task), None);
        }
    }

    /// ADR 0282: whoever gave it to one worker, Ready work nobody has started
    /// goes to whoever is free. Work already started stays, and so does what
    /// the operator chose a worker for.
    #[test]
    fn ready_work_nobody_started_is_shared_whoever_assigned_it() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let assigned = |title: &str, actor: &TaskActivityActor| {
            let task = ready_task(&store, title);
            store
                .assign_task_to_worker_as(task.id, family.first.id, actor)
                .unwrap();
            task.id
        };
        let by_queen = assigned("Assigned before work was shared", &family.queen);
        let by_swarm = assigned("A follow-up Swarm filed", &TaskActivityActor::system());
        let chosen = assigned("The operator's pick", &TaskActivityActor::operator());
        let begun = assigned("Begun and set aside", &family.queen);
        for state in [TaskState::Active, TaskState::Ready] {
            store.transition_task(begun, state).unwrap();
        }
        let second = live(&store, &family.second);

        let pass = store
            .settle_shared_work(1, &HashSet::from([second]))
            .unwrap();

        assert_eq!(pass.returned, [by_queen, by_swarm]);
        assert_eq!(
            pass.handed_over,
            [(by_queen, family.second.id)],
            "the free worker has it in the same pass"
        );
        assert_eq!(
            last_note(&store, by_swarm),
            "Returned to the shared work of petal: nobody has started it, so it does not wait \
             for Petal alone (ADR 0282)."
        );
        for kept in [chosen, begun] {
            assert_eq!(
                store.get_task(kept).unwrap().assigned_worker_id,
                Some(family.first.id)
            );
        }
        let again = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert!(
            again.returned.is_empty(),
            "a hand-over is not taken back: {again:?}"
        );
    }

    /// ADR 0324: work its worker blocked before starting it is everybody's at
    /// once, with its wait, and comes back Ready as shared work.
    #[test]
    fn a_task_blocked_before_anybody_started_it_is_shared_with_its_wait() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let task = ready_task(&store, "Handed over, then blocked").id;
        store
            .route_task_as(task, family.first.id, None, &family.queen)
            .unwrap();
        store
            .settle_shared_work(1, &HashSet::from([first]))
            .unwrap();
        park_for_two_days(&store, task);
        let pass = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert_eq!(pass.returned, [task]);
        let blocked = store.get_task(task).unwrap();
        assert_eq!(blocked.state, TaskState::Blocked);
        assert_eq!(blocked.assigned_worker_id, None);
        assert_eq!(date_waits(&store, task), 1, "with the wait it had");
        assert!(store.task_is_shared(task).unwrap());

        let in_three_days = now(&store) + 3 * 86_400;
        assert_eq!(
            store.resume_cleared_waits(in_three_days).unwrap().resumed,
            [task]
        );
        assert!(store.task_is_shared(task).unwrap());
        assert_eq!(queued_briefings(&store, task), 0, "nobody is briefed on it");
    }

    /// ADR 0324: work somebody has started keeps its worker's name while it is
    /// Blocked, and so does work the operator gave to one worker.
    #[test]
    fn started_or_operator_chosen_work_keeps_its_worker_while_blocked() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        live(&store, &family.first);
        let started = ready_task(&store, "Started, then blocked").id;
        store
            .assign_task_to_worker(started, family.first.id)
            .unwrap();
        store.transition_task(started, TaskState::Active).unwrap();
        park_for_two_days(&store, started);
        let chosen = ready_task(&store, "The operator's choice").id;
        store
            .route_task_as(
                chosen,
                family.first.id,
                Some("Petal knows it"),
                &TaskActivityActor::operator(),
            )
            .unwrap();
        park_for_two_days(&store, chosen);

        let pass = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert!(pass.returned.is_empty(), "{pass:?}");
        for kept in [started, chosen] {
            assert_eq!(
                store.get_task(kept).unwrap().assigned_worker_id,
                Some(family.first.id)
            );
        }
    }

    /// ADR 0316, decision 4: what only its holder can settle keeps its holder.
    /// Queen answers a wait on her to the worker that asked, and a GO runs in
    /// that worker's session. Once it is settled, the task is shared.
    #[test]
    fn unstarted_work_that_waits_on_queen_keeps_the_worker_she_answers() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        live(&store, &family.first);
        let task = ready_task(&store, "Which of the two pages moves?").id;
        store.assign_task_to_worker(task, family.first.id).unwrap();
        store
            .transition_task_with_note(
                task,
                TaskState::Blocked,
                "Waiting on: Queen\nNeeds: which of the two pages moves first",
            )
            .unwrap();
        let held_by = || store.get_task(task).unwrap().assigned_worker_id;
        let pass = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert!(pass.returned.is_empty(), "{pass:?}");
        assert_eq!(held_by(), Some(family.first.id));
        store
            .send_queen_worker_message(
                task,
                family.first.id,
                swarm_domain::WorkerMessagePurpose::AssignedTask,
                "The events page first.",
                None,
                now(&store),
            )
            .expect("her answer reaches the worker that asked");
        store.resume_cleared_waits(now(&store)).unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Ready);

        store.set_queen_grants(true, 1).unwrap();
        let go = |at| {
            store.send_queen_go(
                task,
                family.first.id,
                "Go ahead.",
                "gh workflow run deploy.yml --repo example/petal",
                at,
            )
        };
        go(now(&store)).unwrap();
        let pass = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert!(pass.returned.is_empty(), "its GO has not run: {pass:?}");
        store
            .connection()
            .unwrap()
            .execute("UPDATE queen_go_commands SET consumed_at = unixepoch()", [])
            .unwrap();
        let pass = store.settle_shared_work(1, &HashSet::new()).unwrap();
        assert_eq!(pass.returned, [task]);
        assert_eq!(held_by(), None);
    }

    /// ADR 0282: a hand-over holds while its worker is about to start. Once
    /// that worker starts something else, the task goes to whoever is free.
    #[test]
    fn a_handed_over_task_returns_when_its_worker_starts_other_work_first() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let task = shared_task(&store, &family, "Handed over", "normal").id;
        store
            .settle_shared_work(now(&store), &HashSet::from([first]))
            .unwrap();
        let other = own_task(&store, &family.first, "A review that came back", "normal").id;
        store.transition_task(other, TaskState::Active).unwrap();
        let second = live(&store, &family.second);

        let pass = store
            .settle_shared_work(now(&store), &HashSet::from([second]))
            .unwrap();

        assert_eq!(pass.returned, [task]);
        assert_eq!(pass.handed_over, [(task, family.second.id)]);
        let history = store.list_task_activity(task, 20).unwrap().events;
        assert!(
            history.iter().any(|entry| entry.note
                == "Returned to the shared work of petal: Petal started other work before it, \
                    so whoever is free takes it (ADR 0282)."),
            "{history:?}"
        );
    }

    /// ADR 0318: work its worker blocked while Active comes back while a
    /// hand-over that ranks ahead of it waits for that worker. It stays Ready
    /// with its brief queued, and the hand-over keeps its worker. Work that
    /// ranks ahead of the hand-over still starts as it comes back (ADR 0298),
    /// and the hand-over goes back to shared work as before (ADR 0282).
    #[test]
    fn returned_work_waits_behind_a_hand_over_that_ranks_ahead_of_it() {
        for (returned_priority, handed_priority, returned_starts) in
            [("normal", "urgent", false), ("urgent", "low", true)]
        {
            let store = TaskStore::in_memory().unwrap();
            let family = family(&store);
            let first = live(&store, &family.first);
            let returned = own_task(&store, &family.first, "Rebase the PR", returned_priority).id;
            store.transition_task(returned, TaskState::Active).unwrap();
            let recheck = now(&store) + 2 * 3_600;
            store
                .transition_task_with_note(
                    returned,
                    TaskState::Blocked,
                    &format!(
                        "Waiting on: the card\nNeeds: its command run\nRecheck: {}",
                        swarm_domain::format_rfc3339_seconds(recheck)
                    ),
                )
                .unwrap();
            let handed = shared_task(&store, &family, "Broken for people", handed_priority).id;
            let pass = store
                .settle_shared_work(now(&store), &HashSet::from([first]))
                .unwrap();
            assert_eq!(pass.handed_over, [(handed, family.first.id)]);

            assert_eq!(
                store.resume_cleared_waits(recheck).unwrap().resumed,
                [returned]
            );

            let state = store.get_task(returned).unwrap().state;
            let pass = store.settle_shared_work(recheck, &HashSet::new()).unwrap();
            if returned_starts {
                assert_eq!(state, TaskState::Active, "it ranks ahead, so it starts");
                assert_eq!(pass.returned, [handed]);
            } else {
                assert_eq!(state, TaskState::Ready, "the hand-over goes first");
                assert_eq!(queued_briefings(&store, returned), 1, "its brief waits");
                assert!(pass.returned.is_empty(), "{:?}", pass.returned);
                assert_eq!(
                    store.get_task(handed).unwrap().assigned_worker_id,
                    Some(family.first.id)
                );
            }
        }
    }

    /// ADR 0200: returning a pin releases only what binds the task to its
    /// worker. A Blocked report the worker sent Queen is still delivered.
    #[test]
    fn a_returned_pin_keeps_the_blocked_report_owed_to_queen() {
        let store = TaskStore::in_memory().unwrap();
        let family = family_of(&store, ProviderKind::Codex);
        let session = live(&store, &family.second);
        let task = pinned_by_queen(&store, &family, "Parked by its worker");
        store
            .transition_task_inner(
                task.id,
                TaskState::Blocked,
                "Waits on the vendor's answer.",
                Some(session),
                &TaskActivityActor::worker(family.second.id),
            )
            .unwrap();
        let owed_to_queen = |store: &TaskStore| -> i64 {
            store
                .connection()
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM task_outcome_deliveries
                     WHERE task_id = ?1 AND state = 'queued' AND target_state = 'blocked'",
                    [task.id.to_string()],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(owed_to_queen(&store), 1, "the worker's report is queued");

        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_profiles SET provider = 'claude_code' WHERE id = ?1",
                [family.second.id.to_string()],
            )
            .unwrap();
        let pass = store.settle_shared_work(1, &HashSet::new()).unwrap();

        assert_eq!(pass.returned, vec![task.id]);
        assert!(store.task_is_shared(task.id).unwrap());
        assert_eq!(owed_to_queen(&store), 1, "and still reaches Queen");
    }

    /// ADR 0200: a Shared Blocked task has no holder for the unattended-block
    /// chase to ask, so once nothing holds it, it is Queen's like any block. A
    /// wait that still holds keeps it off her queue.
    #[test]
    fn a_shared_block_nothing_holds_is_queens() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        live(&store, &family.first);
        let [parked, stuck] = ["Parked until a date", "Blocked naming nothing"].map(|title| {
            let task = ready_task(&store, title);
            store
                .route_task_as(task.id, family.first.id, None, &family.queen)
                .unwrap();
            task
        });
        let actionable = |store: &TaskStore| {
            crate::queen_conductor::actionable_count(&store.connection().unwrap(), 1).unwrap()
        };
        let before = actionable(&store);

        park_for_two_days(&store, parked.id);
        store.transition_task(stuck.id, TaskState::Blocked).unwrap();

        for task in [parked.id, stuck.id] {
            assert_eq!(store.get_task(task).unwrap().state, TaskState::Blocked);
            assert!(store.task_is_shared(task).unwrap(), "still Shared");
        }
        assert_eq!(
            actionable(&store),
            before + 1,
            "only the block nothing holds is Queen's"
        );
    }

    #[test]
    fn shared_work_nobody_live_can_take_is_queens() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Waiting for a worker");
        store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();
        let actionable = |store: &TaskStore| {
            crate::queen_conductor::actionable_count(&store.connection().unwrap(), 1).unwrap()
        };
        let owner = |store: &TaskStore| store.get_task(task.id).unwrap().next_move_owner;
        let asleep = actionable(&store);
        assert_eq!(owner(&store), NextMoveOwner::Queen);
        let first = live(&store, &family.first);
        let awake = actionable(&store);
        assert_eq!(
            asleep,
            awake + 1,
            "only while no worker of its repository is live"
        );
        assert_eq!(owner(&store), NextMoveOwner::Worker, "Swarm hands it over");
        store.release_worker_session(first).unwrap();
        assert_eq!(actionable(&store), asleep);
        assert_eq!(owner(&store), NextMoveOwner::Queen);
    }

    /// The operator keeps `worker` out of shared work, from its editor
    /// (ADR 0330).
    fn keep_out(store: &TaskStore, worker: &swarm_domain::WorkerProfile) {
        let kept = store
            .update_worker_profile(
                worker.id,
                &crate::WorkerProfileEdit {
                    no_shared_work: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(kept.no_shared_work);
    }

    /// ADR 0330, done-when: a worker the operator keeps out of shared work is
    /// never handed it, though it rests with nothing of its own and is first
    /// in profile order. What the operator names for it still reaches it.
    /// Seen 2026-12-20: a worker running a costlier model for one pass was
    /// handed shared coding work under a minute after its pinned work ran out.
    #[test]
    fn a_worker_kept_out_of_shared_work_is_never_handed_it() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        keep_out(&store, &family.first);
        let first = live(&store, &family.first);
        let shared = shared_task(&store, &family, "Coding work", "high");
        let now = now(&store);

        let alone = store
            .settle_shared_work(now, &HashSet::from([first]))
            .unwrap();
        assert_eq!(alone.handed_over, Vec::new(), "only the kept-out one rests");
        assert_eq!(
            shared_repository(&store, shared.id).as_deref(),
            Some(REPOSITORY)
        );

        let second = live(&store, &family.second);
        let pass = store
            .settle_shared_work(now, &HashSet::from([first, second]))
            .unwrap();
        assert_eq!(
            pass.handed_over,
            vec![(shared.id, family.second.id)],
            "the first in profile order would have had it"
        );

        let named = own_task(&store, &family.first, "The operator's pass", "normal");
        let pass = store
            .settle_shared_work(now, &HashSet::from([first]))
            .unwrap();
        assert!(!pass.returned.contains(&named.id), "{pass:?}");
        assert_eq!(
            store.get_task(named.id).unwrap().assigned_worker_id,
            Some(family.first.id)
        );
    }

    /// ADR 0330: work Swarm handed a worker before the operator kept it out
    /// of shared work goes back, if it has not started it.
    #[test]
    fn unstarted_shared_work_leaves_a_worker_once_it_is_kept_out() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let first = live(&store, &family.first);
        let shared = shared_task(&store, &family, "Coding work", "normal");
        let now = now(&store);
        let pass = store
            .settle_shared_work(now, &HashSet::from([first]))
            .unwrap();
        assert_eq!(pass.handed_over, vec![(shared.id, family.first.id)]);

        keep_out(&store, &family.first);
        let pass = store
            .settle_shared_work(now, &HashSet::from([first]))
            .unwrap();

        assert_eq!(pass.returned, vec![shared.id]);
        assert_eq!(pass.handed_over, Vec::new(), "not straight back to it");
        assert_eq!(
            last_note(&store, shared.id),
            "Returned to the shared work of petal: the operator keeps Petal out of shared work, \
             so whoever is free takes it (ADR 0330)."
        );
    }

    /// ADR 0330: a worker kept out of shared work is nobody Swarm could hand
    /// it to, live or asleep. With only it live the work is Queen's, as with
    /// nobody live; asleep it is no worker she could wake for a long queue.
    #[test]
    fn a_worker_kept_out_of_shared_work_does_not_count_as_one_to_take_it() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Waiting for a worker");
        store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();
        let owner = |store: &TaskStore| store.get_task(task.id).unwrap().next_move_owner;
        keep_out(&store, &family.second);
        let second = live(&store, &family.second);
        assert_eq!(
            owner(&store),
            NextMoveOwner::Queen,
            "only the kept-out one is live"
        );

        store.release_worker_session(second).unwrap();
        live(&store, &family.first);
        assert_eq!(owner(&store), NextMoveOwner::Worker);
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = unixepoch() - 3 * 3600
                 WHERE task_id = ?1 AND to_state = 'ready'",
                [task.id.to_string()],
            )
            .unwrap();
        assert_eq!(
            owner(&store),
            NextMoveOwner::Worker,
            "the one asleep would not take it, so waking it is no answer"
        );
    }

    /// ADR 0244: a queue whose head has waited past its limit while one of
    /// its repository's workers sleeps is Queen's, by its head alone, in her
    /// wake and in the next move the board shows. Measured 2026-12-11: 88
    /// tasks waited up to 20 hours behind the one worker of three running.
    #[test]
    fn a_queue_waiting_past_its_limit_while_a_worker_sleeps_is_queens() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let older = ready_task(&store, "Waited longest");
        let newer = ready_task(&store, "Waited less");
        for task in [older.id, newer.id] {
            store
                .route_task_as(task, family.first.id, None, &family.queen)
                .unwrap();
            assert!(store.task_is_shared(task).unwrap());
        }
        let now: i64 = store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap();
        let ready_at = |task: swarm_domain::TaskId, at: i64| {
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE task_activity SET occurred_at = ?2
                     WHERE task_id = ?1 AND to_state = 'ready'",
                    rusqlite::params![task.to_string(), at],
                )
                .unwrap();
        };
        let actionable = |store: &TaskStore| {
            crate::queen_conductor::actionable_count(&store.connection().unwrap(), now).unwrap()
        };
        let owner = |task: swarm_domain::TaskId| store.get_task(task).unwrap().next_move_owner;
        let first = live(&store, &family.first);

        // Under two hours, the queue is Swarm's to hand over.
        ready_at(older.id, now - 2 * 3_600 + 60);
        ready_at(newer.id, now - 3_600);
        let within = actionable(&store);
        assert_eq!(owner(older.id), NextMoveOwner::Worker);

        // Past it, its head is Queen's, and only its head.
        ready_at(older.id, now - 3 * 3_600);
        ready_at(newer.id, now - 2 * 3_600 - 60);
        assert_eq!(actionable(&store), within + 1, "the head alone");
        assert_eq!(owner(older.id), NextMoveOwner::Queen);
        assert_eq!(owner(newer.id), NextMoveOwner::Worker);

        // With every worker of the repository live there is nobody to wake.
        let second = live(&store, &family.second);
        assert_eq!(actionable(&store), within);
        assert_eq!(owner(older.id), NextMoveOwner::Worker);

        // Once the head is taken, the next one heads the queue.
        store.release_worker_session(second).unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET assigned_worker_id = ?2 WHERE id = ?1",
                [older.id.to_string(), family.first.id.to_string()],
            )
            .unwrap();
        assert!(!store.task_is_shared(older.id).unwrap());
        assert_eq!(owner(newer.id), NextMoveOwner::Queen);
        store.release_worker_session(first).unwrap();
    }

    /// ADR 0273: a sleeping worker Swarm would refuse to wake does not make a
    /// queue Queen's. The live worker has it, and it is hers again once the
    /// wake is allowed. With nobody live it is hers either way. Measured
    /// 2026-12-12: 253 of her 689 holds in 36 hours only said that a worker
    /// stays asleep.
    #[test]
    fn a_queue_whose_sleeping_workers_may_not_wake_stays_with_its_live_worker() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let task = ready_task(&store, "Waited past its limit");
        store
            .route_task_as(task.id, family.first.id, None, &family.queen)
            .unwrap();
        let now: i64 = {
            let connection = store.connection().unwrap();
            connection
                .execute(
                    "UPDATE task_activity SET occurred_at = unixepoch() - 3 * 3600
                     WHERE task_id = ?1 AND to_state = 'ready'",
                    [task.id.to_string()],
                )
                .unwrap();
            connection
                .query_row("SELECT unixepoch()", [], |row| row.get(0))
                .unwrap()
        };
        let actionable =
            || crate::queen_conductor::actionable_count(&store.connection().unwrap(), now).unwrap();
        let owner = || store.get_task(task.id).unwrap().next_move_owner;
        let first = live(&store, &family.first);
        let hers = actionable();
        assert_eq!(owner(), NextMoveOwner::Queen, "she may wake the second");

        assert!(store.set_held_spare_workers(&[family.second.id]).unwrap());
        assert_eq!(owner(), NextMoveOwner::Worker);
        assert_eq!(actionable(), hers - 1, "her list reads the same rule");
        assert!(
            !store.set_held_spare_workers(&[family.second.id]).unwrap(),
            "an unchanged list is written once"
        );

        store.release_worker_session(first).unwrap();
        assert_eq!(owner(), NextMoveOwner::Queen, "nobody live can take it");
        let first = live(&store, &family.first);
        assert_eq!(owner(), NextMoveOwner::Worker);

        assert!(store.set_held_spare_workers(&[]).unwrap());
        assert_eq!(owner(), NextMoveOwner::Queen, "the wake is allowed again");
        assert_eq!(actionable(), hers);
        store.release_worker_session(first).unwrap();
    }

    /// A shared task waits on a prompt only while nobody else could take it,
    /// and a worker's own task always does (ADR 0272). Measured 2026-12-12: a
    /// queue stood over five hours behind a worker at a prompt, while every
    /// hold on it said the worker was busy.
    #[test]
    fn a_queue_waits_on_a_prompt_only_while_no_other_worker_could_take_it() {
        let store = TaskStore::in_memory().unwrap();
        let family = family(&store);
        let shared = ready_task(&store, "Anyone here could take it");
        store
            .route_task_as(shared.id, family.first.id, None, &family.queen)
            .unwrap();
        assert!(store.task_is_shared(shared.id).unwrap());
        let held = ready_task(&store, "Petal is on this");
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET assigned_worker_id = ?2 WHERE id = ?1",
                [held.id.to_string(), family.first.id.to_string()],
            )
            .unwrap();
        live(&store, &family.first);
        store.transition_task(held.id, TaskState::Active).unwrap();
        assert!(store.stopped_workers().unwrap().is_empty());
        assert!(store.stopped_workers_holding(held.id).unwrap().is_empty());

        let tool = Some("Artifact (read)".to_owned());
        store
            .sync_permission_prompts(
                &[crate::SeenPrompt {
                    worker_id: family.first.id,
                    tool: tool.clone(),
                    no_at: None,
                }],
                &[],
                100,
            )
            .unwrap();
        let stopped = store.stopped_workers().unwrap();
        assert_eq!(stopped.len(), 1);
        assert_eq!(stopped[0].worker_name, "Petal");
        assert_eq!(stopped[0].asks(), "Artifact (read)");
        assert_eq!(stopped[0].since, 100);
        assert_eq!(stopped[0].task_id, Some(held.id.to_string()));
        assert_eq!(stopped[0].task_title.as_deref(), Some("Petal is on this"));
        assert_eq!(stopped[0].ready_behind_it, 1, "its sibling is asleep");
        for task in [shared.id, held.id] {
            assert_eq!(store.stopped_workers_holding(task).unwrap(), stopped);
        }

        // A sibling that runs free of a prompt can take shared work.
        live(&store, &family.second);
        assert!(store.stopped_workers_holding(shared.id).unwrap().is_empty());
        assert_eq!(store.stopped_workers_holding(held.id).unwrap().len(), 1);
        assert_eq!(store.stopped_workers().unwrap()[0].ready_behind_it, 0);

        // Both at a prompt: the queue waits on both, the longest wait first.
        store
            .sync_permission_prompts(
                &[
                    crate::SeenPrompt {
                        worker_id: family.first.id,
                        tool,
                        no_at: None,
                    },
                    crate::SeenPrompt {
                        worker_id: family.second.id,
                        tool: None,
                        no_at: None,
                    },
                ],
                &[],
                160,
            )
            .unwrap();
        let both = store.stopped_workers_holding(shared.id).unwrap();
        assert_eq!(
            both.iter()
                .map(|worker| (worker.worker_name.as_str(), worker.since))
                .collect::<Vec<_>>(),
            [("Petal", 100), ("Petal 2", 160)]
        );
        assert_eq!(both[1].asks(), "a tool Swarm could not name");

        // Answered: nothing waits on it any more.
        store
            .sync_permission_prompts(&[], &[family.first.id], 190)
            .unwrap();
        assert!(store.stopped_workers_holding(shared.id).unwrap().is_empty());
        assert!(store.stopped_workers_holding(held.id).unwrap().is_empty());
    }
}
