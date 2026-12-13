//! Where each Ready task stands, stored once for every reader (ADR 0262,
//! ADR 0263, ADR 0283).
//!
//! The rule is [`swarm_domain::rank_ready_work`]. This loads what it reads and
//! keeps its answer in `ready_places`, so the hand-over, the briefings,
//! Queen's list and the board cannot name different heads. Whoever hands work
//! out refreshes it in its own transaction first. A reader that only shows it
//! may be one delivery pass behind.

use std::str::FromStr;

use rusqlite::{OptionalExtension, Transaction, params};
use swarm_domain::{
    ControlRoomEventKind, DUE_SOON_DAYS, FinishedWork, RankedAt, RankedWork, ReadyEntry,
    ReadyPlace, ReadyPlacedBy, ReadyPlacing, TaskActivityActor, TaskId, TaskPriority, TaskState,
    rank_ready_work,
};

use crate::release_holds::release_waits_for_a_task;
use crate::shared_tasks::{parse_task_id, ready_since};
use crate::task_importance::{read_due_date, read_impact};
use crate::{TaskStore, TaskStoreError, insert_control_room_event, release_holds};

/// The longest reason a placing keeps.
const MAX_PLACING_REASON_CHARS: usize = 500;
/// How far down a queue the operator can drop a task. The drop places
/// everything above it too, and urgent work filed later goes after all of it.
const MAX_PLACES_BY_HAND: usize = 10;
/// The last moment a calendar day is read for, at the start of the year 9999.
/// A clock past it stands still rather than stopping all work.
const LAST_CALENDAR_MOMENT: i64 = 253_370_764_800;

pub(crate) fn migrate_ready_order(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "-- Tasks somebody put first. The latest sequence goes first. A placing
         -- ends when its task starts.
         CREATE TABLE IF NOT EXISTS task_placings (
             sequence INTEGER PRIMARY KEY AUTOINCREMENT,
             task_id TEXT NOT NULL UNIQUE REFERENCES tasks(id) ON DELETE CASCADE,
             placed_by TEXT NOT NULL CHECK (placed_by IN ('operator', 'queen')),
             reason TEXT NOT NULL CHECK (length(reason) BETWEEN 1 AND 500),
             placed_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS ready_places (
             task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
             place INTEGER NOT NULL UNIQUE,
             details TEXT NOT NULL CHECK (json_valid(details))
         );",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// The place of the task aliased `$task`, with unranked work last. A task has
/// none until the next delivery pass, or while it cannot start.
macro_rules! ready_place {
    ($task:literal) => {
        concat!(
            "COALESCE((SELECT ranked.place FROM ready_places ranked WHERE ranked.task_id = ",
            $task,
            ".id), 9223372036854775807)"
        )
    };
}
pub(crate) use ready_place;

/// Ranks the Ready work as it stands in `transaction`, and stores the answer
/// when it differs from the last one. Whether it differed.
pub(crate) fn refresh(transaction: &Transaction<'_>, now: i64) -> Result<bool, TaskStoreError> {
    let at = ranked_at(transaction, now)?;
    let ranked = rank_ready_work(&open_work(transaction, now)?, &open_waits(transaction)?, at)
        .into_iter()
        .map(|(task_id, place)| Ok((task_id.to_string(), place.place, details(&place)?)))
        .collect::<Result<Vec<_>, TaskStoreError>>()?;
    let stored = transaction
        .prepare("SELECT task_id, place, details FROM ready_places ORDER BY place")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<Vec<(String, u32, String)>, _>>()?;
    if ranked == stored {
        return Ok(false);
    }
    transaction.execute("DELETE FROM ready_places", [])?;
    let mut insert = transaction
        .prepare("INSERT INTO ready_places (task_id, place, details) VALUES (?1, ?2, ?3)")?;
    for (task_id, place, details) in &ranked {
        insert.execute(params![task_id, place, details])?;
    }
    Ok(true)
}

/// Refreshes, and tells the open boards when the order moved.
pub(crate) fn refresh_and_announce(
    transaction: &Transaction<'_>,
    now: i64,
) -> Result<(), TaskStoreError> {
    if refresh(transaction, now)? {
        insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    }
    Ok(())
}

/// The moment a ranking is made, with the days as the operator's clock has
/// them: the zone of the Night Watch hours, or UTC where none are set.
fn ranked_at(transaction: &Transaction<'_>, now: i64) -> Result<RankedAt, TaskStoreError> {
    let unreadable = || TaskStoreError::IntegrityFailure(format!("no calendar day at {now}"));
    let moment = now.clamp(0, LAST_CALENDAR_MOMENT);
    let today = crate::night_watch::operators_clock(transaction)?.local_day(moment)?;
    let soon = today
        .checked_add_days(chrono::Days::new(u64::from(DUE_SOON_DAYS)))
        .ok_or_else(unreadable)?;
    let date = |day: chrono::NaiveDate| day.to_string().parse().map_err(|_| unreadable());
    Ok(RankedAt {
        now,
        today: date(today)?,
        soon: date(soon)?,
    })
}

fn details(place: &ReadyPlace) -> Result<String, TaskStoreError> {
    serde_json::to_string(place)
        .map_err(|error| TaskStoreError::IntegrityFailure(format!("ready place: {error}")))
}

/// Whether the task aliased `$task` can hold up what waits on it: agreed to,
/// and not closed. A wait on anything else leads nowhere.
macro_rules! holds_up_others {
    ($task:literal) => {
        concat!(
            "(",
            $task,
            ".removed_at IS NULL AND ",
            $task,
            ".state IN ('ready', 'active', 'blocked', 'review', 'awaiting_release'))"
        )
    };
}

/// Ready, Active and Blocked work, and finished work that has not closed: in
/// Review (ADR 0283), or merged while its release waits for a task (ADR 0280).
/// A Draft lends nothing to what it waits on: Queen has not accepted its
/// priority. A Check whose time has come by `now` carries the day it came due,
/// on the operator's clock (ADR 0291).
pub(crate) fn open_work(
    transaction: &Transaction<'_>,
    now: i64,
) -> Result<Vec<RankedWork>, TaskStoreError> {
    let clock = crate::night_watch::operators_clock(transaction)?;
    let mut statement = transaction.prepare(concat!(
        "SELECT t.id, t.priority, placing.placed_by, placing.sequence,
                CASE WHEN t.state = 'ready'
                  AND NOT EXISTS (SELECT 1 FROM task_decision_membership membership
                      JOIN decision_requests decision ON decision.id = membership.decision_id
                      WHERE membership.task_id = t.id AND decision.state = 'pending')
                  AND NOT EXISTS (SELECT 1 FROM task_prerequisites p
                      LEFT JOIN tasks upstream ON upstream.id = p.prerequisite_id
                      WHERE p.task_id = t.id AND (upstream.id IS NULL
                        OR upstream.removed_at IS NOT NULL OR upstream.state != 'completed'))
                THEN ",
        ready_since!("t"),
        " END,
                COALESCE(t.shared_repository, t.assigned_worker_id),
                known.due_on, known.impact, t.state = 'awaiting_release',
                -- Handed in, and waiting for another task. Before the link
                -- was made it waited for its review alone.
                CASE WHEN t.state = 'review' THEN max(
                    COALESCE((SELECT max(entry.occurred_at) FROM task_activity entry
                        WHERE entry.task_id = t.id AND entry.to_state = 'review'
                          AND entry.kind IN ('created', 'state_changed')), t.created_at),
                    COALESCE((SELECT min(link.created_at) FROM task_prerequisites link
                        JOIN tasks needed ON needed.id = link.prerequisite_id
                        WHERE link.task_id = t.id AND ",
        holds_up_others!("needed"),
        "), 0)) END,
                (SELECT min(check_row.due_at) FROM task_checks check_row
                 WHERE check_row.task_id = t.id AND check_row.result IS NULL
                   AND check_row.due_at <= ?1)
         FROM tasks t LEFT JOIN task_placings placing ON placing.task_id = t.id
         LEFT JOIN task_importance known ON known.task_id = t.id
         WHERE t.removed_at IS NULL AND (t.state IN ('ready', 'active', 'blocked', 'review')
            OR (t.state = 'awaiting_release' AND ",
        release_waits_for_a_task!("t"),
        "))"
    ))?;
    let rows = statement
        .query_map([now], |row| {
            let finished = if row.get(8)? {
                Some(FinishedWork::InHeldRelease)
            } else {
                let since: Option<i64> = row.get(9)?;
                since.map(|since| FinishedWork::InReview { since })
            };
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<String>>(5)?,
                (row.get(6)?, row.get(7)?, finished),
                row.get::<_, Option<i64>>(10)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(
            |(id, priority, placed_by, sequence, since, queue, known, check_due_at)| {
                let check_due_on = check_due_at
                    .map(|due_at| {
                        let day = clock.local_day(due_at.clamp(0, LAST_CALENDAR_MOMENT))?;
                        day.to_string().parse().map_err(|_| {
                            TaskStoreError::IntegrityFailure(format!("no calendar day at {due_at}"))
                        })
                    })
                    .transpose()?;
                Ok(RankedWork {
                    id: parse_task_id(&id)?,
                    priority: TaskPriority::from_str(&priority)
                        .map_err(|_| TaskStoreError::IntegrityFailure("task priority".into()))?,
                    due_on: read_due_date(known.0)?,
                    check_due_on,
                    impact: read_impact(known.1)?,
                    placing: placed_by.zip(sequence).map(|(by, sequence)| ReadyPlacing {
                        by: if by == "operator" {
                            ReadyPlacedBy::Operator
                        } else {
                            ReadyPlacedBy::Queen
                        },
                        sequence,
                    }),
                    ready: since.map(|since| ReadyEntry { since, queue }),
                    finished: known.2,
                })
            },
        )
        .collect()
}

/// Each open task waiting on another open one: the waiting task first. Work in
/// Review waits like the rest (ADR 0283). Merged work waits with its release,
/// and a task that needs it to ship waits too.
pub(crate) fn open_waits(
    transaction: &Transaction<'_>,
) -> Result<Vec<(TaskId, TaskId)>, TaskStoreError> {
    let mut waits = release_holds::held_releases(transaction)?;
    for (waiting, needed) in transaction
        .prepare(concat!(
            "SELECT p.task_id, p.prerequisite_id FROM task_prerequisites p
             JOIN tasks waiting ON waiting.id = p.task_id
             JOIN tasks needed ON needed.id = p.prerequisite_id
             WHERE waiting.removed_at IS NULL
               AND waiting.state IN ('ready', 'active', 'blocked', 'review')
               AND ",
            holds_up_others!("needed")
        ))?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
    {
        waits.push((parse_task_id(&waiting)?, parse_task_id(&needed)?));
    }
    Ok(waits)
}

/// Ends the placing of a task that moved on. A placing says what to take first,
/// so it holds while the task waits to start, and while it is worked on or set
/// aside (ADR 0270). It is done once the work is handed in, stops on a wait, or
/// closes.
pub(crate) fn end_placing(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    from: TaskState,
    to: TaskState,
) -> Result<(), TaskStoreError> {
    let keeps = match to {
        TaskState::Draft | TaskState::Ready | TaskState::Active => true,
        TaskState::Blocked => from != TaskState::Active,
        _ => false,
    };
    if !keeps {
        transaction.execute(
            "DELETE FROM task_placings WHERE task_id = ?1",
            [task_id.to_string()],
        )?;
    }
    Ok(())
}

impl TaskStore {
    /// Puts one task at the front of the order, until it starts (ADR 0262).
    ///
    /// A Blocked task can be placed: it goes first once it returns, and what it
    /// waits on goes first until then.
    ///
    /// # Errors
    /// Refuses a task that has started or is closed, and an empty or overlong
    /// reason.
    pub fn place_task_first(
        &self,
        task_id: TaskId,
        by: ReadyPlacedBy,
        actor: &TaskActivityActor,
        reason: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let reason = valid_reason(reason)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        place(&transaction, task_id, by, reason, now)?;
        note(
            &transaction,
            task_id,
            actor,
            &format!("Placed first: {reason}"),
        )?;
        refresh(&transaction, now)?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(())
    }

    /// The operator's move on the board: `task_id` goes just above `before`.
    ///
    /// Everything its queue shows above that point is placed above it too.
    /// Otherwise the ranking could put the moved task somewhere else than
    /// where the operator dropped it.
    ///
    /// # Errors
    /// Refuses a task with no place in the order, on either side of the move,
    /// and a slot below the first ten of its queue.
    pub fn place_task_before(
        &self,
        task_id: TaskId,
        before: TaskId,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        refresh(&transaction, now)?;
        let place_of = |id: TaskId| -> Result<(i64, Option<String>), TaskStoreError> {
            transaction
                .query_row(
                    "SELECT ranked.place, COALESCE(t.shared_repository, t.assigned_worker_id)
                     FROM ready_places ranked JOIN tasks t ON t.id = ranked.task_id
                     WHERE ranked.task_id = ?1",
                    [id.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .ok_or(TaskStoreError::NotWaitingToStart)
        };
        let (_, queue) = place_of(task_id)?;
        let (below, _) = place_of(before)?;
        let above = transaction
            .prepare(
                "SELECT ranked.task_id FROM ready_places ranked JOIN tasks t ON t.id = ranked.task_id
                 WHERE ranked.place < ?1 AND ranked.task_id != ?2
                   AND COALESCE(t.shared_repository, t.assigned_worker_id) IS ?3
                 ORDER BY ranked.place",
            )?
            .query_map(params![below, task_id.to_string(), queue], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if above.len() >= MAX_PLACES_BY_HAND {
            return Err(TaskStoreError::PlacedTooFarDown);
        }
        // The latest placing goes first, so the lowest of them is placed first.
        let moved = "Moved on the board by the operator";
        place(&transaction, task_id, ReadyPlacedBy::Operator, moved, now)?;
        for id in above.iter().rev() {
            let kept = "Kept above a task the operator moved";
            place(
                &transaction,
                parse_task_id(id)?,
                ReadyPlacedBy::Operator,
                kept,
                now,
            )?;
        }
        note(
            &transaction,
            task_id,
            &TaskActivityActor::operator(),
            &format!("{moved}, to place {} in its queue", above.len() + 1),
        )?;
        refresh(&transaction, now)?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(())
    }

    /// Takes a task's placing away, so the ranking decides its place again.
    ///
    /// # Errors
    /// Refuses a task nobody placed.
    pub fn clear_task_placing(
        &self,
        task_id: TaskId,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let cleared = transaction.execute(
            "DELETE FROM task_placings WHERE task_id = ?1",
            [task_id.to_string()],
        )?;
        if cleared == 0 {
            return Err(TaskStoreError::NotFound);
        }
        note(&transaction, task_id, actor, "No longer placed first")?;
        refresh(&transaction, now)?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        transaction.commit()?;
        Ok(())
    }
}

pub(crate) fn valid_reason(reason: &str) -> Result<&str, TaskStoreError> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > MAX_PLACING_REASON_CHARS {
        return Err(TaskStoreError::InvalidPlacingReason);
    }
    Ok(reason)
}

fn place(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    by: ReadyPlacedBy,
    reason: &str,
    now: i64,
) -> Result<(), TaskStoreError> {
    let waiting: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id = ?1 AND removed_at IS NULL
             AND state IN ('ready', 'blocked'))",
        [task_id.to_string()],
        |row| row.get(0),
    )?;
    if !waiting {
        return Err(TaskStoreError::NotWaitingToStart);
    }
    let by = match by {
        ReadyPlacedBy::Operator => "operator",
        ReadyPlacedBy::Queen => "queen",
    };
    transaction.execute(
        "DELETE FROM task_placings WHERE task_id = ?1",
        [task_id.to_string()],
    )?;
    transaction.execute(
        "INSERT INTO task_placings (task_id, placed_by, reason, placed_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![task_id.to_string(), by, reason, now],
    )?;
    Ok(())
}

pub(crate) fn note(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    actor: &TaskActivityActor,
    note: &str,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, actor_kind, actor_id, note)
         VALUES (?1, 'noted', ?2, ?3, ?4)",
        params![
            task_id.to_string(),
            actor.kind.to_string(),
            actor.id.as_deref(),
            note
        ],
    )?;
    Ok(())
}

/// Ranks as a delivery pass does, for a test that reads without one.
#[cfg(test)]
pub(crate) fn rank_now(store: &TaskStore, now: i64) {
    let mut connection = store.connection().unwrap();
    let transaction = connection.transaction().unwrap();
    refresh(&transaction, now).unwrap();
    transaction.commit().unwrap();
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use swarm_domain::{
        ImportanceChange, NextMoveOwner, ProviderKind, ReadyTier, Task, WorkerId, WorkerSessionId,
    };

    use super::*;

    const DAY: i64 = 24 * 60 * 60;

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn ready(store: &TaskStore, title: &str, priority: &str) -> TaskId {
        let task = store.create_task(title, "/projects/petal-1").unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET priority = ?2 WHERE id = ?1",
                params![task.id.to_string(), priority],
            )
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        task.id
    }

    /// Ready since `days` ago.
    fn waited(store: &TaskStore, task: TaskId, days: i64) {
        // Read before the store is held: one connection, one holder.
        let since = now(store) - days * DAY;
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = ?2
                 WHERE task_id = ?1 AND to_state = 'ready'",
                params![task.to_string(), since],
            )
            .unwrap();
    }

    fn rank(store: &TaskStore) {
        rank_now(store, now(store));
    }

    /// The Ready work in the order the board shows it.
    fn board(store: &TaskStore) -> Vec<Task> {
        store
            .list_tasks()
            .unwrap()
            .into_iter()
            .filter(|task| task.state == TaskState::Ready)
            .collect()
    }

    fn ids(tasks: &[Task]) -> Vec<TaskId> {
        tasks.iter().map(|task| task.id).collect()
    }

    fn operator() -> TaskActivityActor {
        TaskActivityActor::operator()
    }

    fn place_first(store: &TaskStore, task: TaskId, by: ReadyPlacedBy, reason: &str) {
        store
            .place_task_first(task, by, &operator(), reason, now(store))
            .unwrap();
    }

    /// Filed last and important: the case Queen used to solve by hand.
    #[test]
    fn the_board_lists_ready_work_by_rank_and_says_why() {
        let store = TaskStore::in_memory().unwrap();
        let low = ready(&store, "Tidy", "low");
        let normal = ready(&store, "Improve", "normal");
        let high = ready(&store, "Fix what is broken", "high");
        rank(&store);
        let listed = board(&store);
        assert_eq!(ids(&listed), [high, normal, low]);
        let order = listed[0].ready_order.as_ref().unwrap();
        assert_eq!((order.place, order.tier), (1, ReadyTier::High));
        assert_eq!(order.reason, "high priority");
        // The same age that lifts it is said beside it.
        waited(&store, low, 7);
        rank(&store);
        let listed = board(&store);
        assert_eq!(ids(&listed), [low, high, normal]);
        assert_eq!(
            listed[0].ready_order.as_ref().unwrap().reason,
            "low priority, Ready 7 days"
        );
    }

    /// A link made after the work was ranked, and the waiting task's end.
    #[test]
    fn a_link_lifts_what_it_waits_on_until_the_waiting_task_closes() {
        let store = TaskStore::in_memory().unwrap();
        let first = ready(&store, "Normal, and first filed", "normal");
        let needed = ready(&store, "Low", "low");
        let launch = ready(&store, "Launch work", "high");
        store
            .add_task_prerequisite(launch, needed, "Needs it", &operator(), now(&store))
            .unwrap();
        rank(&store);
        let listed = board(&store);
        assert_eq!(ids(&listed), [needed, first, launch]);
        assert_eq!(
            listed[2].ready_order, None,
            "it cannot start, so it has no place and holds nothing up"
        );
        store.transition_task(launch, TaskState::Abandoned).unwrap();
        rank(&store);
        assert_eq!(ids(&board(&store)), [first, needed]);
    }

    /// A low task that got as far as `state` and then was found to need
    /// `needed`.
    fn needs(store: &TaskStore, needed: TaskId, state: TaskState) -> TaskId {
        let task = ready(store, "A low fix", "low");
        store.transition_task(task, TaskState::Active).unwrap();
        store.transition_task(task, state).unwrap();
        link(store, task, needed);
        task
    }

    fn link(store: &TaskStore, waiting: TaskId, needed: TaskId) {
        store
            .add_task_prerequisite(waiting, needed, "Its text", &operator(), now(store))
            .unwrap();
    }

    const HANDED_IN_EARLIER: &str = "UPDATE task_activity SET occurred_at = occurred_at - ?2
         WHERE task_id = ?1 AND to_state = 'review'";
    const LINKED_EARLIER: &str =
        "UPDATE task_prerequisites SET created_at = created_at - ?2 WHERE task_id = ?1";

    fn backdate(store: &TaskStore, tasks: &[TaskId], which: &str, days: i64) {
        let connection = store.connection().unwrap();
        for task in tasks {
            connection
                .execute(which, params![task.to_string(), days * DAY])
                .unwrap();
        }
    }

    /// The tier of `task` after a ranking, and why.
    fn standing(store: &TaskStore, task: TaskId) -> (ReadyTier, String) {
        rank(store);
        let listed = board(store).into_iter().find(|listed| listed.id == task);
        let place = listed.unwrap().ready_order.unwrap();
        (place.tier, place.reason)
    }

    /// Finished work waits for a write nobody has started. It counts as
    /// stopped work does, and from the later of its hand-in and its link: before
    /// that, nothing was waiting for the write.
    #[test]
    fn finished_and_stopped_work_count_for_the_write_they_wait_on() {
        let store = TaskStore::in_memory().unwrap();
        let first = ready(&store, "Normal, and first filed", "normal");
        let write = ready(&store, "The write", "normal");
        needs(&store, write, TaskState::Blocked);
        let finished = [(); 2].map(|()| needs(&store, write, TaskState::Review));

        // Handed in long ago, and linked just now: nothing has waited yet.
        backdate(&store, &finished, HANDED_IN_EARLIER, 30);
        let counted = "3 tasks wait on it, 2 of them finished";
        assert_eq!(
            standing(&store, write),
            (ReadyTier::Normal, format!("normal priority, {counted}"))
        );
        assert_eq!(ids(&board(&store)), [write, first]);
        // Each has waited a day for the write, so together they raise it.
        backdate(&store, &finished, LINKED_EARLIER, 1);
        let waited = "finished work has waited 2 days in all";
        assert_eq!(
            standing(&store, write),
            (
                ReadyTier::High,
                format!("normal priority, {waited}, {counted}")
            )
        );
        // Linked while it was still being worked on, so it counts from the
        // hand-in: 30 days for each of them.
        backdate(&store, &finished, LINKED_EARLIER, 60);
        let waited = "finished work has waited 60 days in all";
        assert_eq!(
            standing(&store, write),
            (
                ReadyTier::WaitedTooLong,
                format!("normal priority, {waited}, {counted}")
            )
        );
    }

    /// An abandoned write has no place, lends nothing, and what was waited on
    /// it does not raise the write that takes over.
    #[test]
    fn work_that_waited_on_an_abandoned_task_starts_waiting_anew() {
        let store = TaskStore::in_memory().unwrap();
        let first = ready(&store, "Normal, and first filed", "normal");
        let write = ready(&store, "The write", "normal");
        let finished = [(); 2].map(|()| needs(&store, write, TaskState::Review));
        backdate(&store, &finished, HANDED_IN_EARLIER, 30);
        backdate(&store, &finished, LINKED_EARLIER, 30);
        assert_eq!(standing(&store, write).0, ReadyTier::WaitedTooLong);

        store.transition_task(write, TaskState::Abandoned).unwrap();
        assert_eq!(
            standing(&store, first),
            (ReadyTier::Normal, "normal priority".to_owned())
        );
        assert_eq!(ids(&board(&store)), [first]);

        let again = ready(&store, "The write, again", "normal");
        for task in finished {
            link(&store, task, again);
        }
        assert_eq!(
            standing(&store, again),
            (
                ReadyTier::Normal,
                "normal priority, 2 finished tasks wait on it".to_owned()
            )
        );
    }

    #[test]
    fn placing_a_task_puts_it_first_and_leaves_the_rest_in_order() {
        let store = TaskStore::in_memory().unwrap();
        let first = ready(&store, "First", "normal");
        let second = ready(&store, "Second", "normal");
        let third = ready(&store, "Third", "low");
        waited(&store, first, 1);
        place_first(&store, third, ReadyPlacedBy::Queen, "Members see it now");
        let listed = board(&store);
        assert_eq!(ids(&listed), [third, first, second]);
        let order = listed[0].ready_order.as_ref().unwrap();
        assert_eq!(order.placed_by, Some(ReadyPlacedBy::Queen));
        let history = store.list_task_activity(third, 5).unwrap().events;
        assert_eq!(
            history.last().unwrap().note,
            "Placed first: Members see it now"
        );
        // Placing it again changes nothing, so nobody checks the order first.
        place_first(&store, third, ReadyPlacedBy::Queen, "Still first");
        assert_eq!(ids(&board(&store)), [third, first, second]);
        // The latest placing goes first, and the operator's before Queen's.
        place_first(&store, second, ReadyPlacedBy::Operator, "Mine");
        place_first(&store, first, ReadyPlacedBy::Queen, "After the operator's");
        assert_eq!(ids(&board(&store)), [second, first, third]);
    }

    /// Nothing else ends it: a placing that outlived its purpose would put a
    /// returned task ahead of work nobody compared it with.
    #[test]
    fn a_placing_ends_when_the_task_starts_or_is_taken_back() {
        let store = TaskStore::in_memory().unwrap();
        let other = ready(&store, "High", "high");
        let placed = ready(&store, "Low", "low");
        place_first(&store, placed, ReadyPlacedBy::Operator, "Before the call");
        // Held, and back: it is still first.
        store.transition_task(placed, TaskState::Blocked).unwrap();
        store.transition_task(placed, TaskState::Ready).unwrap();
        rank(&store);
        assert_eq!(ids(&board(&store)), [placed, other]);
        for state in [TaskState::Active, TaskState::Review, TaskState::Ready] {
            store.transition_task(placed, state).unwrap();
        }
        rank(&store);
        assert_eq!(ids(&board(&store)), [other, placed]);
        // Taken back by hand.
        place_first(&store, placed, ReadyPlacedBy::Operator, "First after all");
        store
            .clear_task_placing(placed, &operator(), now(&store))
            .unwrap();
        assert_eq!(ids(&board(&store)), [other, placed]);
        assert!(matches!(
            store.clear_task_placing(placed, &operator(), now(&store)),
            Err(TaskStoreError::NotFound)
        ));
    }

    #[test]
    fn work_that_has_started_or_closed_cannot_be_placed() {
        let store = TaskStore::in_memory().unwrap();
        let draft = store.create_task("Draft", "/projects/petal-1").unwrap().id;
        let task = ready(&store, "Done", "normal");
        let place = |task| {
            store.place_task_first(
                task,
                ReadyPlacedBy::Queen,
                &operator(),
                "Because",
                now(&store),
            )
        };
        assert!(matches!(
            place(draft),
            Err(TaskStoreError::NotWaitingToStart)
        ));
        for state in [TaskState::Active, TaskState::Review, TaskState::Completed] {
            store.transition_task(task, state).unwrap();
            assert!(matches!(
                place(task),
                Err(TaskStoreError::NotWaitingToStart)
            ));
        }
        let open = ready(&store, "Open", "normal");
        assert!(matches!(
            store.place_task_first(open, ReadyPlacedBy::Queen, &operator(), "  ", 1),
            Err(TaskStoreError::InvalidPlacingReason)
        ));
    }

    /// A drop places everything above it, so a deep one would hold back every
    /// urgent task filed after it.
    #[test]
    fn a_slot_below_the_first_ten_is_left_to_the_ranking() {
        let store = TaskStore::in_memory().unwrap();
        let tasks: Vec<_> = (0..12)
            .map(|index| ready(&store, &format!("Task {index}"), "normal"))
            .collect();
        for (index, task) in tasks.iter().enumerate() {
            waited(&store, *task, 1);
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE task_activity SET occurred_at = occurred_at + ?2
                     WHERE task_id = ?1 AND to_state = 'ready'",
                    params![task.to_string(), index],
                )
                .unwrap();
        }
        rank(&store);
        assert_eq!(ids(&board(&store)), tasks);
        let refused = store.place_task_before(tasks[11], tasks[10], now(&store));
        assert!(matches!(refused, Err(TaskStoreError::PlacedTooFarDown)));
        assert_eq!(ids(&board(&store)), tasks, "nothing moved");
        store
            .place_task_before(tasks[11], tasks[9], now(&store))
            .unwrap();
        assert_eq!(ids(&board(&store))[9], tasks[11]);
        let urgent = ready(&store, "Filed later", "urgent");
        rank(&store);
        assert_eq!(ids(&board(&store))[10], urgent);
    }

    /// The operator drops a task into a slot, and it stays in that slot.
    #[test]
    fn moving_a_task_on_the_board_puts_it_where_it_was_dropped() {
        let store = TaskStore::in_memory().unwrap();
        let [one, two, three, four] = ["high", "normal", "low", "low"]
            .map(|priority| ready(&store, &format!("{priority} task"), priority));
        for (task, days) in [(one, 1), (two, 1), (three, 1), (four, 0)] {
            waited(&store, task, days);
        }
        let moved = |task, before| {
            store.place_task_before(task, before, now(&store)).unwrap();
            ids(&board(&store))
        };
        rank(&store);
        assert_eq!(ids(&board(&store)), [one, two, three, four]);
        assert_eq!(moved(four, two), [one, four, two, three], "up");
        assert_eq!(moved(one, three), [four, two, one, three], "down");
        assert_eq!(moved(three, four), [three, four, two, one], "to the top");
        let draft = store.create_task("Draft", "/projects/petal-1").unwrap().id;
        assert!(matches!(
            store.place_task_before(draft, one, now(&store)),
            Err(TaskStoreError::NotWaitingToStart)
        ));
    }

    fn worker(store: &TaskStore, name: &str, position: i64) -> WorkerId {
        let workspace = format!("/projects/petal-{position}");
        let worker = store
            .create_worker(name, ProviderKind::ClaudeCode, &workspace, false, position)
            .unwrap()
            .id;
        store
            .set_worker_repository(worker, Some("/projects/petal/.git"))
            .unwrap();
        worker
    }

    fn rest(store: &TaskStore, worker: WorkerId) -> WorkerSessionId {
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker, session).unwrap();
        session
    }

    /// Every reader names the same head: the board, Queen's list, the next
    /// hand-over and its briefing.
    #[test]
    fn every_reader_agrees_on_the_head() {
        let store = TaskStore::in_memory().unwrap();
        let (awake, _asleep) = (worker(&store, "Awake", 1), worker(&store, "Asleep", 2));
        let oldest = ready(&store, "Waited longest", "normal");
        let head = ready(&store, "Filed last, and high", "high");
        waited(&store, oldest, 1);
        let session = rest(&store, awake);
        // The first pass shares both and ranks them; the worker is not resting.
        store
            .settle_shared_work(now(&store), &HashSet::new())
            .unwrap();
        let listed = board(&store);
        assert_eq!(ids(&listed), [head, oldest], "the board");
        assert_eq!(listed[0].ready_order.as_ref().unwrap().queue_place, 1);
        assert_eq!(listed[0].next_move_owner, NextMoveOwner::Queen, "her list");
        assert_eq!(listed[1].next_move_owner, NextMoveOwner::Worker);

        let pass = store
            .settle_shared_work(now(&store), &HashSet::from([session]))
            .unwrap();
        assert_eq!(pass.handed_over, [(head, awake)], "the hand-over");
        let note: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'assigned'
                 ORDER BY sequence DESC LIMIT 1",
                [head.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(note.ends_with("It went first: high priority."), "{note}");
        let briefed = store
            .claim_task_dispatches(now(&store), &HashSet::new())
            .unwrap();
        assert_eq!(
            briefed
                .iter()
                .map(|brief| brief.task_id)
                .collect::<Vec<_>>(),
            [head],
            "the briefing"
        );
    }

    /// A worker's own queue is briefed in the same order, and a task that
    /// cannot start does not hold up the one behind it.
    #[test]
    fn a_worker_is_briefed_by_rank_past_work_that_cannot_start() {
        let store = TaskStore::in_memory().unwrap();
        let only = worker(&store, "Only", 1);
        rest(&store, only);
        let low = ready(&store, "Low, filed first", "low");
        let held = ready(&store, "High, and waiting", "high");
        let normal = ready(&store, "Normal", "normal");
        let outside = store
            .create_task("Not started", "/projects/petal-1")
            .unwrap()
            .id;
        store
            .add_task_prerequisite(held, outside, "Needs it", &operator(), now(&store))
            .unwrap();
        for task in [low, held, normal] {
            store
                .assign_task_to_worker_as(task, only, &operator())
                .unwrap();
        }
        let briefed = store
            .claim_task_dispatches(now(&store), &HashSet::new())
            .unwrap();
        assert_eq!(
            briefed
                .iter()
                .map(|brief| brief.task_id)
                .collect::<Vec<_>>(),
            [normal]
        );
        let holds = store.held_task_dispatches(now(&store)).unwrap();
        let behind = holds
            .iter()
            .find(|hold| hold.task_id == low.to_string())
            .unwrap();
        assert_eq!(behind.reason, crate::DispatchHold::WaitingItsTurn);
    }

    /// A priority somebody corrects moves the task at once, and says why.
    #[test]
    fn a_corrected_priority_moves_the_task_and_is_on_its_history() {
        let store = TaskStore::in_memory().unwrap();
        let first = ready(&store, "First", "normal");
        waited(&store, first, 1);
        let second = ready(&store, "Second", "normal");
        rank(&store);
        assert_eq!(ids(&board(&store)), [first, second]);
        let set = |priority, reason: &str| {
            let change = ImportanceChange {
                priority: Some(priority),
                ..ImportanceChange::default()
            };
            store.set_task_importance(second, change, &operator(), reason, now(&store))
        };
        let notes = || -> Vec<String> {
            store
                .connection()
                .unwrap()
                .prepare(
                    "SELECT note FROM task_activity WHERE task_id = ?1 AND kind = 'noted'
                     ORDER BY sequence",
                )
                .unwrap()
                .query_map([second.to_string()], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        set(TaskPriority::High, "Members see it now").unwrap();
        assert_eq!(ids(&board(&store)), [second, first]);
        let said = ["Priority changed from normal to high: Members see it now"];
        assert_eq!(notes(), said);
        set(TaskPriority::High, "Said twice").unwrap();
        assert_eq!(notes(), said, "unchanged, so nothing is written");
        assert!(matches!(
            set(TaskPriority::Low, " "),
            Err(TaskStoreError::InvalidPlacingReason)
        ));
    }

    /// Seven days is counted on the operator's calendar, not on the Hive's
    /// clock: near midnight the two disagree about what day it is.
    #[test]
    fn a_task_is_due_soon_by_the_operators_own_calendar() {
        let store = TaskStore::in_memory().unwrap();
        let high = ready(&store, "High", "high");
        let dated = ready(&store, "Dated", "low");
        let due = |on: &str| {
            let change = ImportanceChange {
                due_on: swarm_domain::FactChange::Set(on.parse().unwrap()),
                ..ImportanceChange::default()
            };
            store
                .set_task_importance(dated, change, &operator(), "The launch plan", 0)
                .unwrap();
        };
        due("2026-12-19");
        // 2026-12-12 03:00Z, which is still Dec 11 in New York.
        let at = 1_797_044_400;
        rank_now(&store, at);
        assert_eq!(ids(&board(&store)), [dated, high]);
        assert_eq!(
            board(&store)[0].ready_order.as_ref().unwrap().reason,
            "due Dec 19"
        );
        let zone = crate::NightWatchConfiguration::new(false, "America/New_York", 22 * 60, 7 * 60);
        store.set_night_watch_configuration(&zone.unwrap()).unwrap();
        rank_now(&store, at);
        assert_eq!(ids(&board(&store)), [high, dated], "eight days away there");
        rank_now(&store, at + DAY);
        assert_eq!(ids(&board(&store)), [dated, high]);
        // A date that moves takes the task with it.
        due("2026-12-30");
        rank_now(&store, at + DAY);
        assert_eq!(ids(&board(&store)), [high, dated]);
    }

    /// Queen's hold on a task covers it until something about that task
    /// changes. Its place moves with the work around it, so it is not evidence.
    #[test]
    fn a_place_that_moves_does_not_uncover_queens_hold() {
        let store = TaskStore::in_memory().unwrap();
        let held = ready(&store, "Held", "normal");
        rank(&store);
        let evidence = || store.queen_task_review_evidence(held).unwrap();
        let before = evidence();
        ready(&store, "Arrives, and goes first", "high");
        rank(&store);
        let place = |task| store.get_task(task).unwrap().ready_order.unwrap().place;
        assert_eq!(place(held), 2);
        assert_eq!(evidence().evidence_revision, before.evidence_revision);
    }

    /// One order, stored once: an unchanged queue is not written again, so an
    /// idle Hive wakes no board.
    #[test]
    fn an_unchanged_order_is_not_written_again() {
        let store = TaskStore::in_memory().unwrap();
        ready(&store, "One", "normal");
        let at = now(&store);
        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        assert!(refresh(&transaction, at).unwrap());
        assert!(!refresh(&transaction, at + 1).unwrap());
    }
}
