//! What merged work waits for before it ships (ADR 0280).
//!
//! Queen parks work in Awaiting release and often writes that it ships only
//! after another task. In words, nothing could act on it: the other task was
//! ranked as if nothing waited, and nobody was told when it was done. A hold
//! records it.
//!
//! A hold is not a prerequisite. A prerequisite stops the task from moving.
//! The parked task is finished and may move as it likes: what waits is its
//! release, or the whole release of its repository.
//!
//! A hold ends by itself, when every task it names has shipped, has joined the
//! same release, or will never finish. Whoever releases the work is told once.
//!
//! A release can also wait for a date, such as a launch (ADR 0293). That date
//! holds it the same way, and ends on the day. And it can wait for one
//! command card's run rather than all of its task (ADR 0296).

use std::fmt::Write as _;

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::{
    ControlRoomEventKind, NamedTask, TaskActivityActor, TaskId, TaskPrerequisiteError, TaskState,
    WorkerId, task_references, validate_task_prerequisite,
};

use crate::messages::MessageEnd;
use crate::release_cards::{excerpt, repository};
use crate::release_waits::{MAX_NAMED_TASKS, RELEASE_WAIT_WINDOW_SECONDS};
use crate::shared_tasks::{parse_task_id, parse_worker_id, sharer};
use crate::spare_workers::{main_of, spare};
use crate::{TaskStore, TaskStoreError, insert_control_room_event, task_prerequisites};

/// How much of a task's title a message or a card names.
const MAX_TITLE_CHARS: usize = 160;

pub(crate) fn migrate_release_holds(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS release_holds (
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             -- The unfinished task its release waits for.
             needed_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             -- 1 when the repository's whole release waits, not this task alone.
             whole_release INTEGER NOT NULL CHECK (whole_release IN (0, 1)),
             reason TEXT NOT NULL CHECK (length(CAST(reason AS BLOB)) BETWEEN 1 AND 2048),
             actor_kind TEXT NOT NULL CHECK (actor_kind IN ('operator', 'worker')),
             actor_id TEXT,
             created_at INTEGER NOT NULL,
             -- When Swarm found it ended and told whoever releases the work.
             ended_at INTEGER,
             PRIMARY KEY (task_id, needed_id),
             CHECK (task_id <> needed_id)
         ) WITHOUT ROWID;",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

pub(crate) fn migrate_release_dates(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS release_dates (
             task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
             -- The release waits until this moment, in unix seconds.
             held_until INTEGER NOT NULL,
             -- Who set the date, or why it waits for it.
             reason TEXT NOT NULL CHECK (length(CAST(reason AS BLOB)) BETWEEN 1 AND 2048),
             actor_kind TEXT NOT NULL CHECK (actor_kind IN ('operator', 'worker')),
             actor_id TEXT,
             created_at INTEGER NOT NULL,
             -- When the date came and Swarm stopped counting it as a hold.
             ended_at INTEGER
         ) WITHOUT ROWID;",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// The release that carries the work done in the folder `$workspace`: its
/// repository's, or the folder's own when no worker's folder names one. One
/// release carries everything merged in its repository, from whichever
/// worker's folder it came.
macro_rules! release_line {
    ($workspace:expr) => {
        concat!(
            "COALESCE(",
            $crate::ready_routing::home_repository!($workspace),
            ", ",
            $workspace,
            ")"
        )
    };
}
pub(crate) use release_line;

/// Whether the hold aliased `$hold` still holds: its task waits for its
/// release, and the task it names can still finish and does not go out with
/// that same release.
macro_rules! release_hold_stands {
    ($hold:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM tasks hold_parked, tasks hold_needed
              WHERE hold_parked.id = ",
            $hold,
            ".task_id AND hold_parked.state = 'awaiting_release'
                AND hold_parked.removed_at IS NULL
                AND hold_needed.id = ",
            $hold,
            ".needed_id AND hold_needed.removed_at IS NULL
                AND hold_needed.state NOT IN ('completed', 'abandoned')
                AND NOT (hold_needed.state = 'awaiting_release' AND ",
            $crate::release_holds::release_line!("hold_needed.workspace"),
            " = ",
            $crate::release_holds::release_line!("hold_parked.workspace"),
            "))"
        )
    };
}
pub(crate) use release_hold_stands;

/// Whether the hold aliased `$hold` is about the task `$id`, done in the
/// folder `$workspace`: its own, or one on the whole release that carries it.
macro_rules! release_hold_covers {
    ($hold:literal, $id:expr, $workspace:expr) => {
        concat!(
            "(",
            $hold,
            ".task_id = ",
            $id,
            " OR (",
            $hold,
            ".whole_release = 1 AND EXISTS(SELECT 1 FROM tasks hold_on
                WHERE hold_on.id = ",
            $hold,
            ".task_id AND ",
            $crate::release_holds::release_line!("hold_on.workspace"),
            " = ",
            $crate::release_holds::release_line!($workspace),
            ")))"
        )
    };
}
pub(crate) use release_hold_covers;

/// Whether the release of the task aliased `$task`, in Awaiting release, waits
/// for work Queen named. Its standing goes to that work (ADR 0280).
macro_rules! release_waits_for_a_task {
    ($task:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM release_holds release_hold WHERE ",
            $crate::release_holds::release_hold_covers!(
                "release_hold",
                concat!($task, ".id"),
                concat!($task, ".workspace")
            ),
            " AND ",
            $crate::release_holds::release_hold_stands!("release_hold"),
            ")"
        )
    };
}
pub(crate) use release_waits_for_a_task;

/// Whether the release of the task aliased `$task` waits for work: a task
/// Queen named (ADR 0280), or a card's run (ADR 0296).
macro_rules! release_waits_for_work {
    ($task:literal) => {
        concat!(
            "(",
            $crate::release_holds::release_waits_for_a_task!($task),
            " OR ",
            $crate::release_card_holds::release_waits_for_a_card!($task),
            ")"
        )
    };
}
pub(crate) use release_waits_for_work;

/// Whether the release of the task aliased `$task` waits for a date the pass
/// has not ended (ADR 0293): one still to come, or one that came while a task
/// still held the same release.
macro_rules! release_date_stands {
    ($task:literal) => {
        concat!(
            "EXISTS(SELECT 1 FROM release_dates release_date WHERE release_date.task_id = ",
            $task,
            ".id AND release_date.ended_at IS NULL)"
        )
    };
}
pub(crate) use release_date_stands;

/// Whether the date in a `release_dates` row ends in the pass at `?1`: it has
/// come, and no task still holds the same release. A date that comes first
/// ends with that task's hold, so one notice names both (ADR 0293).
macro_rules! date_ends {
    () => {
        concat!(
            "release_dates.ended_at IS NULL AND release_dates.held_until <= ?1
             AND NOT EXISTS(SELECT 1 FROM tasks parked
                 WHERE parked.id = release_dates.task_id AND ",
            release_waits_for_work!("parked"),
            ")"
        )
    };
}

/// Whether the release of the task aliased `$task`, in Awaiting release, waits
/// for work Queen named, a card's run or a date she gave (ADR 0280, ADR 0293,
/// ADR 0296). She has
/// said what it waits for, so nobody is asked why it has not shipped, and the
/// named task's own limits chase it.
macro_rules! release_is_held {
    ($task:literal) => {
        concat!(
            "(",
            $crate::release_holds::release_waits_for_work!($task),
            " OR ",
            $crate::release_holds::release_date_stands!($task),
            ")"
        )
    };
}
pub(crate) use release_is_held;

/// When the last hold on the release of the task aliased `$task` ended, a
/// task or a date, or NULL. Its wait for a release starts there.
macro_rules! release_hold_ended {
    ($task:literal) => {
        concat!(
            "NULLIF(max(COALESCE((SELECT max(ended_hold.ended_at) FROM release_holds ended_hold WHERE ",
            $crate::release_holds::release_hold_covers!(
                "ended_hold",
                concat!($task, ".id"),
                concat!($task, ".workspace")
            ),
            "), 0), COALESCE((SELECT ended_date.ended_at FROM release_dates ended_date
                 WHERE ended_date.task_id = ",
            $task,
            ".id), 0)), 0)"
        )
    };
}
pub(crate) use release_hold_ended;

/// What parked work ships after, as Queen names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReleaseHold<'a> {
    pub needed: TaskId,
    /// Whether everything merged in the repository waits with it.
    pub whole_release: bool,
    /// What the release needs from that task.
    pub reason: &'a str,
}

/// What Queen names as she parks a task in Awaiting release.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Parking<'a> {
    /// Who releases it, when that is not its assignee (ADR 0180).
    pub releaser: Option<WorkerId>,
    /// The unfinished task it ships after.
    pub ships_after: Option<ReleaseHold<'a>>,
}

/// What a release waits until when a park names it with no Source line.
pub(crate) const DATE_NAMED_AT_PARK: &str = "named when it was parked";

/// What telling the releasers of ended holds did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EndedReleaseHolds {
    /// How many parked tasks' holds ended.
    pub ended: usize,
    /// How many wait for room in the message queue. The next pass tells them.
    pub deferred: usize,
}

impl TaskStore {
    /// Records that the release of `task`, in Awaiting release, waits for
    /// another task.
    ///
    /// # Errors
    /// Refuses anyone but Queen and the operator, a task that is not in
    /// Awaiting release, and what [`hold_in`] refuses.
    pub fn hold_release(
        &self,
        task: TaskId,
        hold: &ReleaseHold<'_>,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        task_prerequisites::authorize(&transaction, actor)?;
        hold_in(&transaction, task, hold, actor, now)?;
        transaction.commit()?;
        Ok(())
    }

    /// Takes back what the release of `task` was said to wait for. Whether
    /// anything was recorded.
    ///
    /// # Errors
    /// Refuses anyone but Queen and the operator, and an invalid reason.
    pub fn let_release_go(
        &self,
        task: TaskId,
        needed: TaskId,
        reason: &str,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        swarm_domain::validate_prerequisite_reason(reason)?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        task_prerequisites::authorize(&transaction, actor)?;
        let removed = transaction.execute(
            "DELETE FROM release_holds WHERE task_id = ?1 AND needed_id = ?2",
            params![task.to_string(), needed.to_string()],
        )? > 0;
        if removed {
            note(
                &transaction,
                task,
                &format!(
                    "Its release no longer waits for {needed}. {}",
                    reason.trim()
                ),
                actor,
                now,
            )?;
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// Records that the release of `task`, in Awaiting release, waits until
    /// `until` (ADR 0293), or takes the date back when `until` is None.
    /// Whether anything changed.
    ///
    /// # Errors
    /// Refuses anyone but Queen and the operator, a task that is not in
    /// Awaiting release, a time not between an hour and 30 days ahead, and an
    /// empty or oversized reason.
    pub fn hold_release_until(
        &self,
        task: TaskId,
        until: Option<i64>,
        reason: &str,
        actor: &TaskActivityActor,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let reason = reason.trim();
        if reason.is_empty() || reason.len() > MAX_RELEASE_DATE_REASON_BYTES {
            return Err(TaskStoreError::InvalidTaskWait(format!(
                "Say who set the date, or why the release waits for it, in 1 to \
                 {MAX_RELEASE_DATE_REASON_BYTES} bytes."
            )));
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        task_prerequisites::authorize(&transaction, actor)?;
        let changed = if let Some(until) = until {
            if !(swarm_domain::MIN_WAIT_SECONDS..=swarm_domain::MAX_WAIT_SECONDS)
                .contains(&(until - now))
            {
                return Err(TaskStoreError::InvalidTaskWait(
                    swarm_domain::ReleaseDateError::TimeOutOfRange.to_string(),
                ));
            }
            hold_until(&transaction, task, until, reason, actor, now)?
        } else {
            let removed = transaction.execute(
                "DELETE FROM release_dates WHERE task_id = ?1 AND ended_at IS NULL",
                [task.to_string()],
            )? > 0;
            if removed {
                note(
                    &transaction,
                    task,
                    &format!("Its release no longer waits for a date. {reason}"),
                    actor,
                    now,
                )?;
            }
            removed
        };
        transaction.commit()?;
        Ok(changed)
    }

    /// The unfinished tasks `text` names by id that the release of `task` is
    /// not recorded as waiting for, for the answer to a park. Its own Checks
    /// and what goes out with it are left out: neither holds it.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn named_without_a_release_hold(
        &self,
        task: TaskId,
        text: &str,
    ) -> Result<Vec<NamedTask>, TaskStoreError> {
        let connection = self.connection()?;
        let mut named = Vec::new();
        for written in task_references(text) {
            // Two tasks that begin alike cannot be told apart, and this only
            // asks, so it says nothing about either.
            let mut found = crate::hand_back_waits::tasks_written(&connection, &written)?;
            let (Some((id, title, _)), true) = (found.pop(), found.is_empty()) else {
                continue;
            };
            let waits: bool = connection.query_row(
                concat!(
                    "SELECT EXISTS(SELECT 1 FROM tasks needed
                     JOIN tasks parked ON parked.id = ?1
                     WHERE needed.id = ?2 AND needed.id <> parked.id
                       AND needed.state NOT IN ('completed', 'abandoned')
                       AND NOT (needed.state = 'awaiting_release' AND ",
                    release_line!("needed.workspace"),
                    " = ",
                    release_line!("parked.workspace"),
                    ")
                       AND NOT EXISTS(SELECT 1 FROM task_checks own
                           WHERE own.task_id = needed.id AND own.checks_task_id = parked.id)
                       AND NOT EXISTS(SELECT 1 FROM release_holds recorded
                           WHERE recorded.needed_id = needed.id AND ",
                    release_hold_covers!("recorded", "parked.id", "parked.workspace"),
                    "))"
                ),
                params![task.to_string(), id.to_string()],
                |row| row.get(0),
            )?;
            if waits {
                named.push(NamedTask { written, id, title });
            }
        }
        Ok(named)
    }

    /// Ends the holds whose named work is done, and tells whoever releases
    /// each parked task, once (ADR 0280). Its wait for a release starts again
    /// then.
    ///
    /// The message is Swarm's, not Queen's: it authorises no release
    /// (ADR 0180).
    ///
    /// # Errors
    /// Returns a persistence error. A full message queue is not one: that hold
    /// stays untold and the next pass tries again.
    pub fn end_release_holds(&self, now: i64) -> Result<EndedReleaseHolds, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let mut outcome = EndedReleaseHolds::default();
        // A finished task that was reopened holds the release again.
        transaction.execute(
            concat!(
                "UPDATE release_holds SET ended_at = NULL WHERE ended_at IS NOT NULL AND ",
                release_hold_stands!("release_holds")
            ),
            [],
        )?;
        transaction.execute(
            concat!(
                "UPDATE release_card_holds SET ended_at = NULL WHERE ended_at IS NOT NULL AND ",
                crate::release_card_holds::card_hold_stands!("release_card_holds")
            ),
            [],
        )?;
        // The dates that have come end first, so what they held is told
        // below, once, with any task it waited for too (ADR 0293). One that
        // came while a task still holds the same release waits for that
        // task's hold to end, and is told with it.
        let due = due_dates(&transaction, now)?;
        transaction.execute(
            concat!(
                "UPDATE release_dates SET ended_at = ?1 WHERE ",
                date_ends!()
            ),
            [now],
        )?;
        let mut all_ended = ended_holds(&transaction)?;
        for (task, date) in due {
            if let Some(entry) = all_ended.iter_mut().find(|entry| entry.task == task) {
                entry.date = Some(date);
            } else if let Some(mut entry) = dated_release(&transaction, task)? {
                entry.date = Some(date);
                all_ended.push(entry);
            }
        }
        for ended in all_ended {
            let task = ended.task;
            if let Some(releaser) = ended.releaser {
                let body = ended.notice(&transaction)?;
                match TaskStore::insert_task_message(
                    &transaction,
                    task,
                    MessageEnd::swarm(),
                    MessageEnd::worker(releaser),
                    &body,
                    now,
                ) {
                    Ok(_) => {}
                    Err(TaskStoreError::TaskMessageQueueFull) => {
                        // Its date stands until the next pass can tell it.
                        transaction.execute(
                            "UPDATE release_dates SET ended_at = NULL
                             WHERE task_id = ?1 AND ended_at = ?2",
                            params![task.to_string(), now],
                        )?;
                        outcome.deferred += 1;
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
            transaction.execute(
                "UPDATE release_holds SET ended_at = ?2 WHERE task_id = ?1 AND ended_at IS NULL",
                params![task.to_string(), now],
            )?;
            transaction.execute(
                "UPDATE release_card_holds SET ended_at = ?2
                 WHERE task_id = ?1 AND ended_at IS NULL",
                params![task.to_string(), now],
            )?;
            outcome.ended += 1;
        }
        // A hold matters until its task's wait has left the measured window.
        transaction.execute(
            "DELETE FROM release_holds WHERE created_at < ?1
               AND COALESCE(ended_at, 0) < ?1
               AND NOT EXISTS(SELECT 1 FROM tasks parked WHERE parked.id = release_holds.task_id
                   AND parked.state = 'awaiting_release' AND parked.removed_at IS NULL)",
            [now - RELEASE_WAIT_WINDOW_SECONDS],
        )?;
        transaction.execute(
            "DELETE FROM release_dates WHERE created_at < ?1
               AND COALESCE(ended_at, 0) < ?1
               AND NOT EXISTS(SELECT 1 FROM tasks parked WHERE parked.id = release_dates.task_id
                   AND parked.state = 'awaiting_release' AND parked.removed_at IS NULL)",
            [now - RELEASE_WAIT_WINDOW_SECONDS],
        )?;
        transaction.execute(
            "DELETE FROM release_card_holds WHERE created_at < ?1
               AND COALESCE(ended_at, 0) < ?1
               AND NOT EXISTS(SELECT 1 FROM tasks parked
                   WHERE parked.id = release_card_holds.task_id
                   AND parked.state = 'awaiting_release' AND parked.removed_at IS NULL)",
            [now - RELEASE_WAIT_WINDOW_SECONDS],
        )?;
        if outcome.ended > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        Ok(outcome)
    }
}

/// Records a hold on the release of `task`. The caller has authorized `actor`.
///
/// # Errors
/// Refuses a task that is not in Awaiting release, a task the release cannot
/// wait for (finished, or going out with the same release) and a loop of
/// waits. Recording the same wait again replaces what was said of it.
pub(crate) fn hold_in(
    transaction: &Transaction<'_>,
    task: TaskId,
    hold: &ReleaseHold<'_>,
    actor: &TaskActivityActor,
    now: i64,
) -> Result<(), TaskStoreError> {
    let reason = hold.reason.trim();
    let state = task_prerequisites::local_task(transaction, task)?;
    let needed_state = task_prerequisites::local_task(transaction, hold.needed)?;
    if state != TaskState::AwaitingRelease {
        return Err(TaskPrerequisiteError::OnlyParkedWorkHoldsARelease.into());
    }
    let with_it = released_with(transaction, task)?;
    if matches!(needed_state, TaskState::Completed | TaskState::Abandoned)
        || (hold.needed != task && with_it.contains(&hold.needed))
    {
        return Err(TaskPrerequisiteError::ReleaseWaitsOnlyForUnfinishedWork.into());
    }
    let known: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM release_holds
         WHERE task_id = ?1 AND needed_id = ?2 AND reason = ?3 AND whole_release = ?4)",
        params![
            task.to_string(),
            hold.needed.to_string(),
            reason,
            hold.whole_release
        ],
        |row| row.get(0),
    )?;
    if known {
        return Ok(());
    }
    // Everything the hold covers waits with the task, so a path back to any
    // of it is a loop.
    let mut edges = wait_edges(transaction)?;
    if hold.whole_release {
        edges.extend(
            with_it
                .into_iter()
                .filter(|member| *member != task)
                .map(|member| (member, task)),
        );
    }
    validate_task_prerequisite(task, state, hold.needed, reason, &edges)?;
    transaction.execute(
        "INSERT INTO release_holds
             (task_id, needed_id, whole_release, reason, actor_kind, actor_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(task_id, needed_id) DO UPDATE SET
             whole_release = excluded.whole_release, reason = excluded.reason,
             actor_kind = excluded.actor_kind, actor_id = excluded.actor_id,
             created_at = excluded.created_at, ended_at = NULL",
        params![
            task.to_string(),
            hold.needed.to_string(),
            hold.whole_release,
            reason,
            actor.kind.to_string(),
            actor.id,
            now
        ],
    )?;
    let what = if hold.whole_release {
        "This repository's whole release waits for"
    } else {
        "Its release waits for"
    };
    note(
        transaction,
        task,
        &format!("{what} {}: {reason}", hold.needed),
        actor,
        now,
    )
}

/// The longest reason a release date keeps.
pub(crate) const MAX_RELEASE_DATE_REASON_BYTES: usize = 2048;

/// Records that the release of `task` waits until `until` (ADR 0293). The
/// caller has authorized `actor` and checked the time. Whether anything
/// changed: the same date and reason again changes nothing.
///
/// # Errors
/// Refuses a task that is not in Awaiting release.
pub(crate) fn hold_until(
    transaction: &Transaction<'_>,
    task: TaskId,
    until: i64,
    reason: &str,
    actor: &TaskActivityActor,
    now: i64,
) -> Result<bool, TaskStoreError> {
    if task_prerequisites::local_task(transaction, task)? != TaskState::AwaitingRelease {
        return Err(TaskPrerequisiteError::OnlyParkedWorkHoldsARelease.into());
    }
    let known: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM release_dates
         WHERE task_id = ?1 AND held_until = ?2 AND reason = ?3 AND ended_at IS NULL)",
        params![task.to_string(), until, reason],
        |row| row.get(0),
    )?;
    if known {
        return Ok(false);
    }
    transaction.execute(
        "INSERT INTO release_dates
             (task_id, held_until, reason, actor_kind, actor_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(task_id) DO UPDATE SET
             held_until = excluded.held_until, reason = excluded.reason,
             actor_kind = excluded.actor_kind, actor_id = excluded.actor_id,
             created_at = excluded.created_at, ended_at = NULL",
        params![
            task.to_string(),
            until,
            reason,
            actor.kind.to_string(),
            actor.id,
            now
        ],
    )?;
    note(
        transaction,
        task,
        &format!(
            "Its release waits until {}: {reason}",
            swarm_domain::format_rfc3339_seconds(until)
        ),
        actor,
        now,
    )?;
    Ok(true)
}

/// Drops what an earlier stay waited for and no longer does, as the task is
/// parked again. Whoever parks it knows; nobody is told.
pub(crate) fn begin_stay(transaction: &Transaction<'_>, task: TaskId) -> rusqlite::Result<()> {
    transaction.execute(
        concat!(
            "DELETE FROM release_holds WHERE task_id = ?1 AND NOT ",
            release_hold_stands!("release_holds")
        ),
        [task.to_string()],
    )?;
    transaction.execute(
        "DELETE FROM release_dates WHERE task_id = ?1 AND ended_at IS NOT NULL",
        [task.to_string()],
    )?;
    transaction.execute(
        concat!(
            "DELETE FROM release_card_holds WHERE task_id = ?1 AND NOT ",
            crate::release_card_holds::card_hold_stands!("release_card_holds")
        ),
        [task.to_string()],
    )?;
    Ok(())
}

/// Each parked task whose release waits, then the task it waits for, oldest
/// hold first. A hold on a whole release gives a pair for everything merged in
/// its repository. A hold on a card names the card's task, after the holds on
/// tasks (ADR 0296).
pub(crate) fn held_releases(
    connection: &Connection,
) -> Result<Vec<(TaskId, TaskId)>, TaskStoreError> {
    let mut held = held_on_tasks(connection)?;
    held.extend(crate::release_card_holds::held_for_cards(connection)?);
    Ok(held)
}

fn held_on_tasks(connection: &Connection) -> Result<Vec<(TaskId, TaskId)>, TaskStoreError> {
    connection
        .prepare(concat!(
            "SELECT parked.id, release_hold.needed_id FROM release_holds release_hold
             JOIN tasks parked ON parked.state = 'awaiting_release'
              AND parked.removed_at IS NULL AND ",
            release_hold_covers!("release_hold", "parked.id", "parked.workspace"),
            " WHERE ",
            release_hold_stands!("release_hold"),
            " ORDER BY release_hold.created_at, release_hold.needed_id, parked.id"
        ))?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(parked, needed)| Ok((parse_task_id(&parked)?, parse_task_id(&needed)?)))
        .collect()
}

/// Every wait of one task on another: the links, and the releases that wait
/// for a task.
pub(crate) fn wait_edges(
    transaction: &Transaction<'_>,
) -> Result<Vec<(TaskId, TaskId)>, TaskStoreError> {
    let mut edges = task_prerequisites::links(transaction)?;
    // Not a card hold: a card runs while its task is open, so waiting for one
    // closes no loop through the task (ADR 0296).
    edges.extend(held_on_tasks(transaction)?);
    Ok(edges)
}

/// Everything that goes out with the same release as `task`, itself included.
fn released_with(connection: &Connection, task: TaskId) -> Result<Vec<TaskId>, TaskStoreError> {
    connection
        .prepare(concat!(
            "SELECT parked.id FROM tasks parked JOIN tasks one ON one.id = ?1
             WHERE parked.state = 'awaiting_release' AND parked.removed_at IS NULL AND ",
            release_line!("parked.workspace"),
            " = ",
            release_line!("one.workspace"),
            " ORDER BY parked.id"
        ))?
        .query_map([task.to_string()], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .map(|id| parse_task_id(id))
        .collect()
}

/// What the releases in the folder `workspace` wait for at `now`, as the
/// operator's card says it: one line for each task, with its state and who
/// has it, and each date still to come.
pub(crate) fn what_releases_wait_for(
    connection: &Connection,
    workspace: &str,
    now: i64,
) -> Result<Vec<String>, TaskStoreError> {
    Ok(connection
        .prepare(concat!(
            "SELECT DISTINCT needed.title, needed.id, needed.state, worker.name
             FROM tasks parked JOIN release_holds release_hold ON ",
            release_hold_covers!("release_hold", "parked.id", "parked.workspace"),
            " JOIN tasks needed ON needed.id = release_hold.needed_id
             LEFT JOIN worker_profiles worker ON worker.id = needed.assigned_worker_id
             WHERE parked.workspace = ?1 AND parked.state = 'awaiting_release'
               AND parked.removed_at IS NULL AND ",
            release_hold_stands!("release_hold"),
            " ORDER BY needed.id"
        ))?
        .query_map([workspace], |row| {
            let (title, id): (String, String) = (row.get(0)?, row.get(1)?);
            let (state, worker): (String, Option<String>) = (row.get(2)?, row.get(3)?);
            let state = state.replace('_', " ");
            Ok(format!(
                "\"{}\" ({id}): {state}{}",
                excerpt(&title, MAX_TITLE_CHARS),
                worker.map_or(String::new(), |name| format!(", with {name}"))
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .chain(
            connection
                .prepare(
                    "SELECT DISTINCT release_date.held_until, release_date.reason
                     FROM tasks parked JOIN release_dates release_date
                       ON release_date.task_id = parked.id AND release_date.ended_at IS NULL
                         AND release_date.held_until > ?2
                     WHERE parked.workspace = ?1 AND parked.state = 'awaiting_release'
                       AND parked.removed_at IS NULL
                     ORDER BY release_date.held_until",
                )?
                .query_map(params![workspace, now], |row| {
                    let (until, reason): (i64, String) = (row.get(0)?, row.get(1)?);
                    Ok(format!(
                        "the date {} ({})",
                        swarm_domain::format_rfc3339_seconds(until),
                        excerpt(&reason, MAX_TITLE_CHARS)
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?,
        )
        .chain(crate::release_card_holds::cards_releases_wait_for(
            connection, workspace,
        )?)
        .collect())
}

/// One parked task whose holds have all ended.
struct Ended {
    task: TaskId,
    /// Who releases it: the worker Queen named, or its assignee, or the main
    /// worker in a spare worker's place (ADR 0252). None when nobody does.
    releaser: Option<WorkerId>,
    /// Whether the repository's whole release waited with it.
    whole_release: bool,
    workspace: String,
    needed: Vec<Needed>,
    /// The date it waited for, when that came in this pass (ADR 0293).
    date: Option<HeldDate>,
}

/// A date a release waited for, and who set it.
struct HeldDate {
    until: i64,
    reason: String,
}

struct Needed {
    /// "card " for a card, nothing for a task.
    kind: &'static str,
    id: String,
    title: String,
    /// What became of it.
    became: String,
    /// Whether what the release needed from it exists.
    arrived: bool,
}

/// Whoever releases the task aliased `parked`, as `releaser`: the worker Queen
/// named, or its assignee, or the main worker in a spare worker's place
/// (ADR 0252).
macro_rules! releaser_of_parked {
    () => {
        concat!(
            " LEFT JOIN task_releasers named ON named.task_id = parked.id
              LEFT JOIN worker_profiles named_worker
                ON named_worker.id = named.worker_id AND named_worker.archived_at IS NULL
              LEFT JOIN worker_profiles chosen
                ON chosen.id = COALESCE(named_worker.id, parked.assigned_worker_id)
              LEFT JOIN worker_profiles releaser
                ON releaser.id = CASE WHEN ",
            spare!("chosen"),
            " THEN ",
            main_of!("chosen"),
            " ELSE chosen.id END"
        )
    };
}

/// The dates that end in this pass, with who set each.
fn due_dates(connection: &Connection, now: i64) -> Result<Vec<(TaskId, HeldDate)>, TaskStoreError> {
    connection
        .prepare(concat!(
            "SELECT task_id, held_until, reason FROM release_dates WHERE ",
            date_ends!(),
            " ORDER BY task_id"
        ))?
        .query_map([now], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(task, until, reason)| Ok((parse_task_id(&task)?, HeldDate { until, reason })))
        .collect()
}

/// A parked task whose date has come, when nothing else holds its release:
/// who releases it, and where. None when it is no longer parked, or a task
/// still holds it, whose own end tells.
fn dated_release(connection: &Connection, task: TaskId) -> Result<Option<Ended>, TaskStoreError> {
    let row: Option<(Option<String>, String)> = connection
        .query_row(
            concat!(
                "SELECT releaser.id, parked.workspace FROM tasks parked",
                releaser_of_parked!(),
                " WHERE parked.id = ?1 AND parked.state = 'awaiting_release'
                   AND parked.removed_at IS NULL AND NOT ",
                release_is_held!("parked")
            ),
            [task.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    row.map(|(releaser, workspace)| {
        Ok(Ended {
            task,
            releaser: releaser.as_deref().map(parse_worker_id).transpose()?,
            whole_release: false,
            workspace,
            needed: Vec::new(),
            date: None,
        })
    })
    .transpose()
}

/// The parked tasks whose holds have ended and whose releaser was not told,
/// while nothing else holds their release.
fn ended_holds(connection: &Connection) -> Result<Vec<Ended>, TaskStoreError> {
    let mut statement = connection.prepare(concat!(
        "SELECT parked.id, releaser.id, release_hold.whole_release,
                parked.workspace, needed.id, needed.title, needed.state,
                needed.removed_at IS NOT NULL
         FROM release_holds release_hold
         JOIN tasks parked ON parked.id = release_hold.task_id
         JOIN tasks needed ON needed.id = release_hold.needed_id",
        releaser_of_parked!(),
        " WHERE release_hold.ended_at IS NULL
           AND parked.state = 'awaiting_release' AND parked.removed_at IS NULL
           AND NOT ",
        release_is_held!("parked"),
        " ORDER BY parked.id, release_hold.created_at, needed.id"
    ))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                (
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, String>(3)?,
                ),
                (
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, bool>(7)?,
                ),
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut ended: Vec<Ended> = Vec::new();
    for ((parked, releaser, whole, workspace), (id, title, state, removed)) in rows {
        let task = parse_task_id(&parked)?;
        // The rows come task by task.
        if ended.last().is_none_or(|last| last.task != task) {
            ended.push(Ended {
                task,
                releaser: releaser.as_deref().map(parse_worker_id).transpose()?,
                whole_release: false,
                workspace,
                needed: Vec::new(),
                date: None,
            });
        }
        let Some(entry) = ended.last_mut() else {
            continue;
        };
        entry.whole_release |= whole;
        let (became, arrived) = match state.as_str() {
            _ if removed => ("was removed from the board", false),
            "abandoned" => ("was abandoned", false),
            "awaiting_release" => ("now goes out with the same release", true),
            _ => ("is completed", true),
        };
        entry.needed.push(Needed {
            kind: "",
            id,
            title,
            became: became.to_owned(),
            arrived,
        });
    }
    for card in crate::release_card_holds::ended_card_holds(connection)? {
        let task = card.task;
        let index = if let Some(index) = ended.iter().position(|entry| entry.task == task) {
            index
        } else {
            let Some(entry) = dated_release(connection, task)? else {
                continue;
            };
            ended.push(entry);
            ended.len() - 1
        };
        ended[index].needed.push(Needed {
            kind: "card ",
            id: card.id,
            title: card.title,
            became: card.became,
            arrived: card.arrived,
        });
    }
    Ok(ended)
}

impl Ended {
    /// Swarm's one message to whoever releases it.
    fn notice(&self, connection: &Connection) -> Result<String, TaskStoreError> {
        let what = if self.whole_release {
            let count = released_with(connection, self.task)?.len();
            format!(
                "The release of {} ({count} merged {})",
                repository(&self.workspace),
                if count == 1 { "task" } else { "tasks" }
            )
        } else {
            "This task's release".to_owned()
        };
        let mut body = format!("Swarm notice, not an instruction. {what} no longer waits:");
        if let Some(date) = &self.date {
            let _ = write!(
                body,
                " the date it was held until, {}, has come ({}).",
                swarm_domain::format_rfc3339_seconds(date.until),
                excerpt(&date.reason, MAX_TITLE_CHARS)
            );
        }
        for needed in self.needed.iter().take(MAX_NAMED_TASKS) {
            let _ = write!(
                body,
                " {}\"{}\" ({}) {}.",
                needed.kind,
                excerpt(&needed.title, MAX_TITLE_CHARS),
                needed.id,
                needed.became
            );
        }
        if self.needed.len() > MAX_NAMED_TASKS {
            let _ = write!(
                body,
                " So did {} more.",
                self.needed.len() - MAX_NAMED_TASKS
            );
        }
        body.push_str(if self.needed.iter().all(|needed| needed.arrived) {
            " Nothing recorded holds it now. This message authorises nothing. If Queen's go \
             covers what is left, do it and record it. If it does not, ask her for it on this \
             task with swarm_message_queen."
        } else {
            " What the release needed from it will not come that way. This message authorises \
             nothing. Ask Queen on this task, with swarm_message_queen, whether the release goes \
             out without it."
        });
        Ok(body)
    }
}

/// Writes what changed on the parked task's history.
pub(crate) fn note(
    transaction: &Transaction<'_>,
    task: TaskId,
    text: &str,
    actor: &TaskActivityActor,
    now: i64,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
         VALUES (?1, 'noted', ?2, ?3, ?4)",
        params![task.to_string(), text, actor.kind.to_string(), actor.id],
    )?;
    transaction.execute(
        "UPDATE tasks SET updated_at = ?2 WHERE id = ?1",
        params![task.to_string(), now],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use swarm_domain::{ReadyTier, WorkerSessionId};

    use super::*;
    use crate::ready_order::rank_now;
    use crate::release_waits::tests::{
        Hive, MERGED, PARKED, another_worker, hive, park, park_by, raise_all, record_merge,
        swarm_messages, waiting_rows, waits_on,
    };

    const FERN: &str = "/workspace/fern";
    /// Long past an unmeasured repository's threshold (ADR 0180).
    const LATE: i64 = MERGED + 3 * 24 * 60 * 60;

    fn operator() -> TaskActivityActor {
        TaskActivityActor::operator()
    }

    /// The store's own clock, which stamps a move.
    fn clock(hive: &Hive) -> i64 {
        hive.store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    /// Ready work in another repository.
    fn needed(hive: &Hive, title: &str) -> TaskId {
        let task = hive.store.create_task(title, FERN).unwrap();
        hive.store
            .transition_task(task.id, TaskState::Ready)
            .unwrap();
        task.id
    }

    fn hold(
        hive: &Hive,
        task: TaskId,
        needed: TaskId,
        whole_release: bool,
    ) -> Result<(), TaskStoreError> {
        hive.store.hold_release(
            task,
            &ReleaseHold {
                needed,
                whole_release,
                reason: "its strings",
            },
            &operator(),
            PARKED + 60,
        )
    }

    fn finish(hive: &Hive, task: TaskId, session: WorkerSessionId) {
        hive.store.assign_task(task, session).unwrap();
        hive.store.transition_task(task, TaskState::Active).unwrap();
        hive.store.transition_task(task, TaskState::Review).unwrap();
        hive.store
            .transition_task(task, TaskState::Completed)
            .unwrap();
    }

    /// Three merged tasks wait for one small task in another repository. Said
    /// only in words, it was ranked as if nothing waited.
    #[test]
    fn work_a_release_waits_for_is_ranked_by_all_the_release_carries() {
        let hive = hive();
        let alone = needed(&hive, "Filed first, and nothing waits on it");
        let strings = needed(&hive, "Write the strings");
        let swap = park(&hive, "The swap", PARKED);
        park(&hive, "A merged fix", PARKED);
        let urgent = park(&hive, "A merged fix that matters", PARKED);
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET priority = 'high' WHERE id = ?1",
                [urgent.to_string()],
            )
            .unwrap();
        let order = || {
            rank_now(&hive.store, clock(&hive));
            hive.store
                .list_tasks()
                .unwrap()
                .into_iter()
                .filter(|task| task.state == TaskState::Ready)
                .map(|task| (task.id, task.ready_order.unwrap()))
                .collect::<Vec<_>>()
        };

        assert_eq!(order()[0].0, alone);
        hold(&hive, swap, strings, true).unwrap();
        let ranked = order();
        assert_eq!(ranked[0].0, strings);
        assert_eq!(ranked[0].1.tier, ReadyTier::High);
        assert_eq!(
            ranked[0].1.reason,
            "normal priority, needed by high work, holds up the release of 3 tasks"
        );

        // The swap alone waits, so it alone stands behind it.
        hold(&hive, swap, strings, false).unwrap();
        let ranked = order();
        assert_eq!(ranked[0].0, strings, "it still holds one up");
        assert_eq!(
            ranked[0].1.reason,
            "normal priority, holds up the release of 1 task"
        );
    }

    /// Queen said what it waits for, so nobody is asked why it has not
    /// shipped, and its release mates are asked about as before.
    #[test]
    fn a_held_release_is_chased_by_nobody_until_the_wait_is_over() {
        let hive = hive();
        let (_, fern) = another_worker(&hive, "Fern", FERN);
        let strings = needed(&hive, "Write the strings");
        let swap = park(&hive, "The swap", PARKED);
        record_merge(&hive, swap, MERGED, MERGED + 60);
        assert_eq!(
            hive.store
                .merged_work_waiting_candidates(LATE)
                .unwrap()
                .len(),
            1
        );
        raise_all(&hive, LATE);
        assert_eq!(waiting_rows(&hive, LATE).len(), 1);

        hold(&hive, swap, strings, true).unwrap();
        assert!(
            waiting_rows(&hive, LATE).is_empty(),
            "the row goes with the answer"
        );
        assert!(raise_all(&hive, LATE).is_empty());
        assert_eq!(
            hive.store.end_release_holds(LATE).unwrap(),
            EndedReleaseHolds::default(),
            "it still waits"
        );

        // It ends by itself, and whoever releases it is told once.
        let told_before = swarm_messages(&hive, swap).len();
        finish(&hive, strings, fern);
        assert_eq!(hive.store.end_release_holds(LATE).unwrap().ended, 1);
        assert_eq!(hive.store.end_release_holds(LATE + 60).unwrap().ended, 0);
        let told = swarm_messages(&hive, swap);
        assert_eq!(told.len(), told_before + 1);
        let body = &told.last().unwrap().body;
        assert!(
            body.starts_with(
                "Swarm notice, not an instruction. The release of petal (1 merged task) no \
                 longer waits: \"Write the strings\" ("
            ),
            "{body}"
        );
        assert!(
            body.contains(") is completed. Nothing recorded holds it now."),
            "{body}"
        );
        assert!(body.contains("This message authorises nothing."), "{body}");

        // The wait starts where the hold ended, not at the merge.
        assert!(raise_all(&hive, LATE + 60).is_empty());
        let later = LATE + 24 * 60 * 60 + 60;
        assert_eq!(raise_all(&hive, later).len(), 1);
    }

    #[test]
    fn a_hold_on_one_task_leaves_the_rest_of_its_release_alone() {
        let hive = hive();
        let strings = needed(&hive, "Write the strings");
        let swap = park(&hive, "The swap", PARKED);
        let fix = park(&hive, "A merged fix", PARKED);
        for task in [swap, fix] {
            record_merge(&hive, task, MERGED, MERGED + 60);
        }
        hold(&hive, swap, strings, false).unwrap();
        raise_all(&hive, LATE);
        let rows = waiting_rows(&hive, LATE);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].task_id, Some(fix), "{}", rows[0].reason);
        // Everything waits with it once Queen says so.
        hold(&hive, swap, strings, true).unwrap();
        assert!(waiting_rows(&hive, LATE).is_empty());
    }

    /// What the release needed will not come, and only Queen can say whether
    /// it goes out without it.
    #[test]
    fn abandoned_work_ends_the_hold_and_sends_the_releaser_to_queen() {
        let hive = hive();
        let strings = needed(&hive, "Write the strings");
        let swap = park(&hive, "The swap", PARKED);
        hold(&hive, swap, strings, false).unwrap();
        hive.store
            .transition_task(strings, TaskState::Abandoned)
            .unwrap();
        assert_eq!(hive.store.end_release_holds(LATE).unwrap().ended, 1);
        let told = swarm_messages(&hive, swap);
        let body = &told.last().unwrap().body;
        assert!(
            body.starts_with("Swarm notice, not an instruction. This task's release no longer"),
            "{body}"
        );
        assert!(
            body.contains("was abandoned. What the release needed from it will not come that way."),
            "{body}"
        );
        // Reopened, it holds the release again, and its end is told again.
        hive.store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET state = 'ready' WHERE id = ?1",
                [strings.to_string()],
            )
            .unwrap();
        assert_eq!(hive.store.end_release_holds(LATE + 60).unwrap().ended, 0);
        hive.store
            .transition_task(strings, TaskState::Abandoned)
            .unwrap();
        assert_eq!(hive.store.end_release_holds(LATE + 120).unwrap().ended, 1);
    }

    /// Work of the same repository that merges goes out with it.
    #[test]
    fn work_that_joins_the_same_release_holds_it_no_longer() {
        let hive = hive();
        let later_fix = crate::release_waits::tests::reviewed_task(&hive, "The other half");
        let swap = park(&hive, "The swap", PARKED);
        hold(&hive, swap, later_fix, true).unwrap();
        assert_eq!(hive.store.end_release_holds(LATE).unwrap().ended, 0);
        hive.store
            .transition_task(later_fix, TaskState::AwaitingRelease)
            .unwrap();
        assert_eq!(hive.store.end_release_holds(LATE).unwrap().ended, 1);
        let told = swarm_messages(&hive, swap);
        assert!(
            told.last()
                .unwrap()
                .body
                .contains("now goes out with the same release. Nothing recorded holds it now."),
            "{}",
            told.last().unwrap().body
        );
        assert!(matches!(
            hold(&hive, swap, later_fix, true),
            Err(TaskStoreError::TaskPrerequisite(
                TaskPrerequisiteError::ReleaseWaitsOnlyForUnfinishedWork
            ))
        ));
    }

    /// Two releases that each wait for the other would never ship, and neither
    /// would a link back into what a release holds.
    #[test]
    fn waits_that_would_close_a_loop_are_refused() {
        let hive = hive();
        let (_, fern) = another_worker(&hive, "Fern", FERN);
        let swap = park(&hive, "The swap", PARKED);
        let mate = park(&hive, "A merged fix", PARKED);
        let api = park_by(&hive, fern, "The API", PARKED);
        hold(&hive, swap, api, true).unwrap();
        assert!(matches!(
            hold(&hive, api, mate, false),
            Err(TaskStoreError::TaskPrerequisite(
                TaskPrerequisiteError::Cycle
            ))
        ));
        let strings = needed(&hive, "Write the strings");
        waits_on(&hive, strings, mate);
        assert!(
            matches!(
                hold(&hive, api, strings, false),
                Err(TaskStoreError::TaskPrerequisite(
                    TaskPrerequisiteError::Cycle
                ))
            ),
            "through a link"
        );
        let unrelated = needed(&hive, "Other work");
        hold(&hive, api, unrelated, false).unwrap();
        assert!(
            matches!(
                hive.store.add_task_prerequisite(
                    unrelated,
                    swap,
                    "it needs the swap",
                    &operator(),
                    PARKED
                ),
                Err(TaskStoreError::TaskPrerequisite(
                    TaskPrerequisiteError::Cycle
                ))
            ),
            "a link reads the holds too"
        );
    }

    #[test]
    fn only_parked_work_names_what_its_release_waits_for_and_only_queen_or_the_operator_says_it() {
        let hive = hive();
        let strings = needed(&hive, "Write the strings");
        let active = needed(&hive, "Not merged yet");
        assert!(matches!(
            hold(&hive, active, strings, false),
            Err(TaskStoreError::TaskPrerequisite(
                TaskPrerequisiteError::OnlyParkedWorkHoldsARelease
            ))
        ));
        let swap = park(&hive, "The swap", PARKED);
        assert!(
            hive.store
                .hold_release(
                    swap,
                    &ReleaseHold {
                        needed: strings,
                        whole_release: false,
                        reason: "its strings",
                    },
                    &TaskActivityActor::worker(hive.worker),
                    PARKED,
                )
                .is_err()
        );
        hold(&hive, swap, strings, true).unwrap();
        assert!(
            hive.store
                .let_release_go(swap, strings, "It does not need them.", &operator(), PARKED)
                .unwrap()
        );
        assert!(
            !hive
                .store
                .let_release_go(swap, strings, "It does not need them.", &operator(), PARKED)
                .unwrap()
        );
        let notes: Vec<String> = hive
            .store
            .list_task_activity(swap, 10)
            .unwrap()
            .events
            .into_iter()
            .map(|event| event.note)
            .filter(|note| note.contains("release"))
            .collect();
        assert_eq!(
            notes,
            [
                format!("This repository's whole release waits for {strings}: its strings"),
                format!("Its release no longer waits for {strings}. It does not need them."),
            ]
        );
    }

    /// ADR 0293: Queen gives the date a merged release waits for. Nobody is
    /// asked why it has not shipped before then, whoever releases it is told
    /// on the day, once, and its wait for a release starts there.
    #[test]
    fn a_release_held_until_a_date_is_chased_by_nobody_and_told_on_the_day() {
        let hive = hive();
        let swap = park(&hive, "The swap", PARKED);
        record_merge(&hive, swap, MERGED, MERGED + 60);
        raise_all(&hive, LATE);
        assert_eq!(waiting_rows(&hive, LATE).len(), 1);

        let until = LATE + 2 * 24 * 60 * 60;
        let reason = "go-live, decision 0199aaaa-0000-7000-8000-000000000001";
        assert!(
            hive.store
                .hold_release_until(swap, Some(until), reason, &operator(), LATE)
                .unwrap()
        );
        assert!(
            !hive
                .store
                .hold_release_until(swap, Some(until), reason, &operator(), LATE)
                .unwrap(),
            "the same date again changes nothing"
        );
        assert!(
            waiting_rows(&hive, LATE).is_empty(),
            "the row goes with the date"
        );
        let told_before = swarm_messages(&hive, swap).len();
        assert!(raise_all(&hive, until - 60).is_empty());
        assert_eq!(hive.store.end_release_holds(until - 60).unwrap().ended, 0);
        assert_eq!(swarm_messages(&hive, swap).len(), told_before);

        assert_eq!(hive.store.end_release_holds(until).unwrap().ended, 1);
        assert_eq!(hive.store.end_release_holds(until + 60).unwrap().ended, 0);
        let told = swarm_messages(&hive, swap);
        assert_eq!(told.len(), told_before + 1, "told once");
        let notice = told.last().unwrap();
        let body = &notice.body;
        assert!(
            body.starts_with(&format!(
                "Swarm notice, not an instruction. This task's release no longer waits: the \
                 date it was held until, {}, has come ({reason}). Nothing recorded holds it now.",
                swarm_domain::format_rfc3339_seconds(until)
            )),
            "{body}"
        );
        assert_eq!(notice.recipient_worker_id, Some(hive.worker.to_string()));

        // The wait starts where the date ended, not at the merge.
        assert!(raise_all(&hive, until + 60).is_empty());
        assert_eq!(raise_all(&hive, until + 24 * 60 * 60 + 60).len(), 1);
    }

    /// A date and a task on one release end in one notice, once both are over.
    #[test]
    fn a_release_waiting_for_a_task_and_a_date_is_told_once_when_both_are_over() {
        let hive = hive();
        let (_, fern) = another_worker(&hive, "Fern", FERN);
        let upgrade = needed(&hive, "Upgrade the database");
        let swap = park(&hive, "The swap", PARKED);
        hold(&hive, swap, upgrade, false).unwrap();
        let until = LATE + 24 * 60 * 60;
        hive.store
            .hold_release_until(swap, Some(until), "go-live", &operator(), LATE)
            .unwrap();
        finish(&hive, upgrade, fern);
        assert_eq!(
            hive.store.end_release_holds(LATE).unwrap().ended,
            0,
            "the date still holds it"
        );
        assert_eq!(hive.store.end_release_holds(until).unwrap().ended, 1);
        let told = swarm_messages(&hive, swap);
        assert_eq!(told.len(), 1);
        assert!(
            told[0]
                .body
                .contains("has come (go-live). \"Upgrade the database\" ("),
            "{}",
            told[0].body
        );
        assert!(
            told[0]
                .body
                .contains(") is completed. Nothing recorded holds it now.")
        );
    }

    /// A date that comes while a task still holds the same release is told
    /// with that task's end, in its one notice. Until then nobody is told,
    /// and the operator's card no longer lists the date as a wait.
    #[test]
    fn a_date_that_comes_while_a_task_holds_the_release_is_told_with_that_task() {
        let hive = hive();
        let (_, fern) = another_worker(&hive, "Fern", FERN);
        let upgrade = needed(&hive, "Upgrade the database");
        let swap = park(&hive, "The swap", PARKED);
        hold(&hive, swap, upgrade, false).unwrap();
        let until = LATE + 24 * 60 * 60;
        hive.store
            .hold_release_until(swap, Some(until), "go-live", &operator(), LATE)
            .unwrap();
        let workspace = hive.store.get_task(swap).unwrap().workspace;
        let card_lists_the_date = |now| {
            what_releases_wait_for(&hive.store.connection().unwrap(), &workspace, now)
                .unwrap()
                .iter()
                .any(|line| line.starts_with("the date "))
        };
        assert!(card_lists_the_date(LATE), "a date still to come is a wait");

        assert_eq!(
            hive.store.end_release_holds(until).unwrap().ended,
            0,
            "the task still holds it"
        );
        assert!(swarm_messages(&hive, swap).is_empty());
        assert!(!card_lists_the_date(until + 60), "the date has come");

        finish(&hive, upgrade, fern);
        assert_eq!(
            hive.store.end_release_holds(until + 3_600).unwrap().ended,
            1
        );
        let told = swarm_messages(&hive, swap);
        assert_eq!(told.len(), 1);
        assert!(
            told[0]
                .body
                .contains("has come (go-live). \"Upgrade the database\" ("),
            "{}",
            told[0].body
        );
        assert!(
            told[0]
                .body
                .contains(") is completed. Nothing recorded holds it now.")
        );
        assert_eq!(
            hive.store.end_release_holds(until + 7_200).unwrap().ended,
            0
        );
        assert_eq!(swarm_messages(&hive, swap).len(), 1, "told once");
    }

    /// Only parked work waits for a date, only Queen or the operator gives
    /// one, between an hour and 30 days ahead, and either takes it back.
    #[test]
    fn only_queen_or_the_operator_gives_parked_work_a_date_within_range() {
        let hive = hive();
        let ready = needed(&hive, "Not parked");
        let swap = park(&hive, "The swap", PARKED);
        let give = |task, until, actor: &TaskActivityActor| {
            hive.store
                .hold_release_until(task, Some(until), "go-live", actor, PARKED)
        };
        assert!(matches!(
            give(ready, PARKED + 86_400, &operator()),
            Err(TaskStoreError::TaskPrerequisite(
                TaskPrerequisiteError::OnlyParkedWorkHoldsARelease
            ))
        ));
        assert!(
            give(
                swap,
                PARKED + 86_400,
                &TaskActivityActor::worker(hive.worker)
            )
            .is_err()
        );
        for until in [PARKED + 60, PARKED + 31 * 86_400] {
            assert!(
                matches!(
                    give(swap, until, &operator()),
                    Err(TaskStoreError::InvalidTaskWait(ref why)) if why.contains("30 days")
                ),
                "{until}"
            );
        }
        assert!(
            hive.store
                .hold_release_until(swap, Some(PARKED + 86_400), "", &operator(), PARKED)
                .is_err(),
            "a date says who set it"
        );
        give(swap, PARKED + 86_400, &operator()).unwrap();
        let take_back = || {
            hive.store
                .hold_release_until(swap, None, "Launch moved up.", &operator(), PARKED)
                .unwrap()
        };
        assert!(take_back());
        assert!(!take_back(), "nothing left to take back");
        assert_eq!(
            hive.store.end_release_holds(PARKED + 86_400).unwrap().ended,
            0
        );
        let notes: Vec<String> = hive
            .store
            .list_task_activity(swap, 10)
            .unwrap()
            .events
            .into_iter()
            .map(|event| event.note)
            .filter(|note| note.contains("release"))
            .collect();
        assert_eq!(
            notes,
            [
                format!(
                    "Its release waits until {}: go-live",
                    swarm_domain::format_rfc3339_seconds(PARKED + 86_400)
                ),
                "Its release no longer waits for a date. Launch moved up.".to_owned(),
            ]
        );
    }

    /// A park's "Held until:" line records the date with the move, and one
    /// Swarm cannot act on refuses the park, leaving the task in Review.
    #[test]
    fn a_park_names_its_date_on_a_line_or_parks_nothing() {
        let hive = hive();
        let swap = crate::release_waits::tests::reviewed_task(&hive, "The swap");
        let park_with = |note: &str| {
            hive.store.transition_task_parking(
                swap,
                TaskState::AwaitingRelease,
                note,
                Parking::default(),
                &operator(),
            )
        };
        let refused = park_with("Accepted, not merged.\nHeld until: Tue Dec 22").unwrap_err();
        assert!(
            matches!(&refused, TaskStoreError::InvalidTaskWait(why) if why.contains("Held until: <UTC time")),
            "{refused:?}"
        );
        assert_eq!(hive.store.get_task(swap).unwrap().state, TaskState::Review);

        let until = clock(&hive) + 3 * 24 * 60 * 60;
        park_with(&format!(
            "Accepted, not merged.\nHeld until: {}\nSource: decision 0199aaaa-0000-7000-8000-000000000001",
            swarm_domain::format_rfc3339_seconds(until)
        ))
        .unwrap();
        let dated = |hive: &Hive| -> Vec<(i64, String, bool)> {
            hive.store
                .connection()
                .unwrap()
                .prepare("SELECT held_until, reason, ended_at IS NOT NULL FROM release_dates")
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(
            dated(&hive),
            [(
                until,
                "decision 0199aaaa-0000-7000-8000-000000000001".to_owned(),
                false
            )]
        );

        // Back to work and parked again, the date still stands; once it has
        // come, the next stay starts without it.
        let again = |state| hive.store.transition_task(swap, state).unwrap();
        again(TaskState::Active);
        again(TaskState::Review);
        again(TaskState::AwaitingRelease);
        assert_eq!(dated(&hive).len(), 1);
        hive.store.end_release_holds(until).unwrap();
        assert!(dated(&hive)[0].2, "the date has come");
        again(TaskState::Active);
        again(TaskState::Review);
        again(TaskState::AwaitingRelease);
        assert!(dated(&hive).is_empty());
    }

    /// The park and what it ships after are one write: a park refused for the
    /// hold leaves the task where it was.
    #[test]
    fn parking_records_what_the_work_ships_after_or_parks_nothing() {
        let hive = hive();
        let strings = needed(&hive, "Write the strings");
        let swap = crate::release_waits::tests::reviewed_task(&hive, "The swap");
        let park_after = |needed| {
            hive.store.transition_task_parking(
                swap,
                TaskState::AwaitingRelease,
                "Merged.",
                Parking {
                    releaser: None,
                    ships_after: Some(ReleaseHold {
                        needed,
                        whole_release: true,
                        reason: "its strings",
                    }),
                },
                &operator(),
            )
        };
        assert!(park_after(swap).is_err());
        assert_eq!(hive.store.get_task(swap).unwrap().state, TaskState::Review);
        park_after(strings).unwrap();
        let board = hive.store.list_tasks().unwrap();
        let row = board.iter().find(|task| task.id == swap).unwrap();
        let behind = row.lane_through.as_ref().expect("the row names the wait");
        assert_eq!(
            (behind.task_id, behind.title.as_str()),
            (strings, "Write the strings")
        );

        // Back to work and parked again, it still waits for what is unfinished
        // and forgets what is not.
        let again = |state| hive.store.transition_task(swap, state).unwrap();
        again(TaskState::Active);
        assert_eq!(hive.store.end_release_holds(clock(&hive)).unwrap().ended, 0);
        again(TaskState::Review);
        again(TaskState::AwaitingRelease);
        assert_eq!(held(&hive), [(swap, strings)]);
        again(TaskState::Active);
        hive.store
            .transition_task(strings, TaskState::Abandoned)
            .unwrap();
        again(TaskState::Review);
        again(TaskState::AwaitingRelease);
        assert!(held(&hive).is_empty());
        assert_eq!(hive.store.end_release_holds(clock(&hive)).unwrap().ended, 0);
        assert!(swarm_messages(&hive, swap).is_empty());
    }

    fn held(hive: &Hive) -> Vec<(TaskId, TaskId)> {
        held_releases(&hive.store.connection().unwrap()).unwrap()
    }

    /// The note of a park is read for unfinished work it names, so a wait that
    /// is only in words is caught where it is written.
    #[test]
    fn a_park_note_that_names_unfinished_work_is_asked_about_once_it_is_not_recorded() {
        let hive = hive();
        let strings = needed(&hive, "Write the strings");
        let swap = park(&hive, "The swap", PARKED);
        let mate = park(&hive, "A merged fix", PARKED);
        let text = format!("Merged. Ships after {strings}, with {mate}. Task {swap}.");
        let named = |text: &str| {
            hive.store
                .named_without_a_release_hold(swap, text)
                .unwrap()
                .into_iter()
                .map(|task| task.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(named(&text), [strings]);
        assert!(named("Merged.").is_empty());
        hold(&hive, mate, strings, true).unwrap();
        assert!(named(&text).is_empty(), "its whole release waits for it");
    }

    /// Nothing is lost or said twice when Swarm restarts between the work
    /// finishing and the releaser hearing of it.
    #[test]
    fn a_restart_keeps_the_hold_and_the_ending_is_told_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hive.db");
        let (swap, strings);
        {
            let hive = Hive::at(TaskStore::open(&path).unwrap());
            strings = needed(&hive, "Write the strings");
            swap = park(&hive, "The swap", PARKED);
            hold(&hive, swap, strings, true).unwrap();
            hive.store
                .transition_task(strings, TaskState::Abandoned)
                .unwrap();
        }
        for (now, ended) in [(LATE, 1), (LATE + 60, 0)] {
            let store = TaskStore::open(&path).unwrap();
            assert_eq!(store.end_release_holds(now).unwrap().ended, ended);
            assert_eq!(store.task_messages(swap).unwrap().len(), 1);
        }
    }
}
