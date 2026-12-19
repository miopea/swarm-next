//! Follow-up checks' storage (ADR 0222, ADR 0324): each kept with the task
//! whose handoff asked for it, its clock started by the deployment it names.
//!
//! A check waits with no date until its deployment is recorded, then until its
//! After has passed. Once it is due Swarm gives it to a free worker to read
//! (`check_hand_outs`), and the answer is written on the finished task
//! (`check_results`). Until ADR 0324 each was a task of its own, which the
//! step that made `kept_checks` closed.
//!
//! A check whose bar is a count read at one moment is due at its deployment
//! (ADR 0233). One whose task closes with no deployment that starts it counts
//! from the closing (ADR 0261), so none waits for a deployment that is not
//! coming.

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{
    CHECK_AT_ONCE_SECONDS, CheckEnvironment, CheckId, CheckRequest, HiveId, TaskId, TaskPriority,
    TaskState, WorkerId,
};

use crate::{ControlRoomEventKind, TaskStoreError, insert_control_room_event};

/// A check as [`swarm_domain::TaskCheck`] reads it, from the `kept_checks` row
/// aliased `c`.
macro_rules! kept_check_json {
    () => {
        "json_object(
             'id', c.id, 'checks_task_id', c.checks_task_id,
             'checks_task_title', (SELECT title FROM tasks WHERE id = c.checks_task_id),
             'what', c.what, 'after_seconds', c.after_seconds,
             'environment', c.environment, 'pass_when', c.pass_when,
             'stays_with', c.stays_with, 'started_at', c.started_at, 'due_at', c.due_at,
             'with_worker', (SELECT hand.worker_id FROM check_hand_outs hand
                             WHERE hand.check_id = c.id AND hand.ended_at IS NULL),
             'result', c.result, 'reading', c.reading, 'closed_at', c.closed_at,
             'follow_up_task_id', c.follow_up_task_id)"
    };
}
pub(crate) use kept_check_json;

/// The Check tasks of before ADR 0324. They stay as the record of which old
/// tasks were checks, so a day's count of handed-in work leaves them out.
pub(crate) fn migrate_task_checks(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_checks (
             task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
             checks_task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             what TEXT NOT NULL CHECK (length(what) BETWEEN 1 AND 600),
             after_seconds INTEGER NOT NULL CHECK (after_seconds BETWEEN 3600 AND 2592000),
             environment TEXT NOT NULL CHECK (environment IN ('development','production')),
             pass_when TEXT NOT NULL CHECK (length(pass_when) BETWEEN 1 AND 600),
             filed_at INTEGER NOT NULL,
             started_at INTEGER,
             due_at INTEGER,
             result TEXT CHECK (result IS NULL OR result IN ('pass','fail')),
             follow_up_task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
             CHECK ((started_at IS NULL) = (due_at IS NULL)),
             CHECK (follow_up_task_id IS NULL OR result = 'fail'),
             CHECK (checks_task_id != task_id)
         );
         CREATE INDEX IF NOT EXISTS task_checks_by_checked ON task_checks(checks_task_id);",
    )?;
    transaction.pragma_update(None, "user_version", version)
}

/// A Check line may say "at once" (ADR 0233), so an After of 0 joins the hour
/// to thirty days. `SQLite` cannot alter a CHECK, so this is a rebuild, and
/// every row keeps its values.
///
/// Guarded on the table being there and not yet widened, because the
/// migration tests rewind `user_version` without rewinding the tables.
pub(crate) fn migrate_check_at_once(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    let shape: Option<String> = transaction
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'task_checks'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if shape.is_some_and(|sql| !sql.contains("after_seconds = 0")) {
        transaction.execute_batch(
            "PRAGMA legacy_alter_table = ON;
             ALTER TABLE task_checks RENAME TO task_checks_v252;
             CREATE TABLE task_checks (
                 task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
                 checks_task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                 what TEXT NOT NULL CHECK (length(what) BETWEEN 1 AND 600),
                 after_seconds INTEGER NOT NULL
                     CHECK (after_seconds = 0 OR after_seconds BETWEEN 3600 AND 2592000),
                 environment TEXT NOT NULL CHECK (environment IN ('development','production')),
                 pass_when TEXT NOT NULL CHECK (length(pass_when) BETWEEN 1 AND 600),
                 filed_at INTEGER NOT NULL,
                 started_at INTEGER,
                 due_at INTEGER,
                 result TEXT CHECK (result IS NULL OR result IN ('pass','fail')),
                 follow_up_task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
                 CHECK ((started_at IS NULL) = (due_at IS NULL)),
                 CHECK (follow_up_task_id IS NULL OR result = 'fail'),
                 CHECK (checks_task_id != task_id)
             );
             INSERT INTO task_checks
                 (task_id, checks_task_id, what, after_seconds, environment, pass_when,
                  filed_at, started_at, due_at, result, follow_up_task_id)
             SELECT task_id, checks_task_id, what, after_seconds, environment, pass_when,
                    filed_at, started_at, due_at, result, follow_up_task_id
             FROM task_checks_v252;
             DROP TABLE task_checks_v252;
             CREATE INDEX IF NOT EXISTS task_checks_by_checked ON task_checks(checks_task_id);
             PRAGMA legacy_alter_table = OFF;",
        )?;
    }
    transaction.pragma_update(None, "user_version", version)
}

/// The tables ADR 0324 adds.
fn make_kept_checks(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS kept_checks (
             id TEXT PRIMARY KEY,
             checks_task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             what TEXT NOT NULL CHECK (length(what) BETWEEN 1 AND 600),
             after_seconds INTEGER NOT NULL
                 CHECK (after_seconds = 0 OR after_seconds BETWEEN 3600 AND 2592000),
             environment TEXT NOT NULL CHECK (environment IN ('development','production')),
             pass_when TEXT NOT NULL CHECK (length(pass_when) BETWEEN 1 AND 600),
             stays_with TEXT REFERENCES worker_profiles(id) ON DELETE SET NULL,
             stays_because TEXT,
             filed_at INTEGER NOT NULL,
             started_at INTEGER,
             due_at INTEGER,
             result TEXT CHECK (result IN ('pass','fail','task','dropped')),
             reading TEXT,
             closed_at INTEGER,
             closed_by TEXT REFERENCES worker_profiles(id) ON DELETE SET NULL,
             follow_up_task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
             CHECK ((started_at IS NULL) = (due_at IS NULL)),
             CHECK ((result IS NULL) = (closed_at IS NULL)),
             CHECK (follow_up_task_id IS NULL OR result IN ('fail','task'))
         );
         CREATE INDEX IF NOT EXISTS kept_checks_by_checked ON kept_checks(checks_task_id);
         CREATE INDEX IF NOT EXISTS kept_checks_open ON kept_checks(due_at) WHERE result IS NULL;
         CREATE TABLE IF NOT EXISTS check_hand_outs (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             check_id TEXT NOT NULL REFERENCES kept_checks(id) ON DELETE CASCADE,
             worker_id TEXT NOT NULL REFERENCES worker_profiles(id) ON DELETE CASCADE,
             message_id TEXT NOT NULL,
             -- Its worker was asleep, so its message wakes it first.
             wakes INTEGER NOT NULL CHECK (wakes IN (0,1)),
             handed_at INTEGER NOT NULL,
             -- When its worker last came to rest with it.
             rests_since INTEGER,
             ended_at INTEGER,
             ended_as TEXT CHECK (ended_as IN ('answered','unanswered','withdrawn')),
             CHECK ((ended_at IS NULL) = (ended_as IS NULL))
         );
         CREATE UNIQUE INDEX IF NOT EXISTS check_hand_outs_one_per_check
             ON check_hand_outs(check_id) WHERE ended_at IS NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS check_hand_outs_one_per_worker
             ON check_hand_outs(worker_id) WHERE ended_at IS NULL;",
    )
}

/// Checks kept with the work they read, and who has been given one
/// (ADR 0324).
///
/// Every Check task's check moves over under its task's id, so a note that
/// names it still finds it, and every open one closes its task. One with an
/// unanswered card on it, or that other open work waits for, stays a task: an
/// answer or a wait would otherwise lead nowhere.
///
/// Written out here rather than through this module's functions, which follow
/// the schema of the day.
pub(crate) fn migrate_kept_checks(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    make_kept_checks(transaction)?;
    transaction.execute_batch(
        "CREATE TEMP TABLE moving_checks AS
         SELECT c.task_id AS id, t.state AS state,
                c.result IS NULL AND t.removed_at IS NULL
                  AND t.state NOT IN ('completed','abandoned') AS open,
                EXISTS (SELECT 1 FROM task_decision_membership m
                        JOIN decision_requests d ON d.id = m.decision_id
                        WHERE m.task_id = t.id AND d.state = 'pending')
                  OR EXISTS (SELECT 1 FROM task_prerequisites p
                             JOIN tasks waiting ON waiting.id = p.task_id
                             WHERE p.prerequisite_id = t.id AND waiting.removed_at IS NULL
                               AND waiting.state NOT IN ('completed','abandoned'))
                  OR t.state = 'review' AS stays_a_task
         FROM task_checks c JOIN tasks t ON t.id = c.task_id
         WHERE c.task_id NOT IN (SELECT id FROM kept_checks);

         INSERT INTO kept_checks
             (id, checks_task_id, what, after_seconds, environment, pass_when, stays_with,
              stays_because, filed_at, started_at, due_at, result, reading, closed_at, closed_by,
              follow_up_task_id)
         SELECT c.task_id, c.checks_task_id, c.what, c.after_seconds, c.environment, c.pass_when,
                CASE WHEN moving.open THEN pin.worker_id END,
                CASE WHEN moving.open THEN pin.reason END,
                c.filed_at, c.started_at,
                -- A date its worker put it back to stands.
                CASE WHEN c.due_at IS NOT NULL AND moving.open AND t.state = 'blocked'
                     THEN max(c.due_at, coalesce(t.blocked_until, c.due_at)) ELSE c.due_at END,
                CASE WHEN c.result IS NOT NULL THEN c.result
                     WHEN NOT moving.open THEN 'dropped'
                     WHEN moving.stays_a_task THEN 'task' END,
                (SELECT substr(said.note, 1, 2000) FROM task_activity said
                 WHERE said.task_id = t.id AND said.kind = 'state_changed'
                   AND said.to_state = CASE WHEN c.result IS NULL THEN t.state ELSE 'review' END
                   AND NOT (c.result IS NULL AND moving.open)
                   AND coalesce(said.note, '') <> ''
                 ORDER BY said.sequence DESC LIMIT 1),
                CASE WHEN c.result IS NOT NULL OR NOT moving.open OR moving.stays_a_task
                     THEN coalesce((SELECT max(moved.occurred_at) FROM task_activity moved
                                    WHERE moved.task_id = t.id AND moved.kind = 'state_changed'
                                      AND (c.result IS NULL OR moved.to_state = 'review')),
                                   t.updated_at) END,
                CASE WHEN c.result IS NOT NULL
                     THEN (SELECT w.id FROM worker_profiles w WHERE w.id = t.assigned_worker_id) END,
                CASE WHEN c.result IS NULL AND moving.open AND moving.stays_a_task THEN c.task_id
                     ELSE c.follow_up_task_id END
         FROM task_checks c JOIN tasks t ON t.id = c.task_id
         JOIN moving_checks moving ON moving.id = c.task_id
         LEFT JOIN task_routes pin ON pin.route = 'pinned'
              AND pin.worker_id = t.assigned_worker_id
              AND pin.activity_sequence = (SELECT max(entry.sequence) FROM task_activity entry
                  WHERE entry.task_id = t.id AND entry.kind IN ('assigned','unassigned'));

         DELETE FROM moving_checks WHERE NOT open OR stays_a_task;",
    )?;
    if transaction.query_row("SELECT EXISTS(SELECT 1 FROM moving_checks)", [], |row| {
        row.get(0)
    })? {
        close_moved_check_tasks(transaction)?;
    }
    transaction.execute_batch("DROP TABLE moving_checks;")?;
    transaction.pragma_update(None, "user_version", version)
}

/// Closes the tasks whose checks `migrate_kept_checks` moved. Apart, because a
/// database from before the first Check may have no table of assignments.
fn close_moved_check_tasks(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "DELETE FROM task_outcome_deliveries
          WHERE state = 'queued' AND task_id IN (SELECT id FROM moving_checks);
         DELETE FROM task_dispatches WHERE state = 'queued' AND assignment_id IN (
             SELECT id FROM task_assignments
             WHERE released_at IS NULL AND task_id IN (SELECT id FROM moving_checks));
         UPDATE task_assignments SET released_at = unixepoch()
          WHERE released_at IS NULL AND task_id IN (SELECT id FROM moving_checks);
         INSERT INTO task_activity (task_id, kind, from_state, to_state, note, actor_kind, actor_id)
         SELECT moving.id, 'state_changed', moving.state, 'abandoned',
                'Nothing was given up: this check is kept with the task it reads, '
                || c.checks_task_id || ', and Swarm gives it to a free worker when it is due '
                || '(ADR 0324).', 'system', NULL
         FROM moving_checks moving JOIN task_checks c ON c.task_id = moving.id;
         UPDATE tasks SET state = 'abandoned', blocked_until = NULL, updated_at = unixepoch()
          WHERE id IN (SELECT id FROM moving_checks);",
    )
}

/// Reads the Check line a move to Review or Awaiting release carries
/// (ADR 0222).
pub(crate) fn read_handoff(
    target: TaskState,
    note: &str,
) -> Result<Option<CheckRequest>, TaskStoreError> {
    if !matches!(target, TaskState::Review | TaskState::AwaitingRelease) {
        return Ok(None);
    }
    swarm_domain::parse_check_line(note)
        .map_err(|error| TaskStoreError::InvalidCheck(error.message()))
}

/// Cuts `text` to at most `bytes`, on a character boundary.
pub(crate) fn clip(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }
    let mut end = bytes.saturating_sub(3);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

pub(crate) fn duration_words(seconds: i64) -> String {
    let plural = |count: i64, unit: &str| {
        if count == 1 {
            format!("1 {unit}")
        } else {
            format!("{count} {unit}s")
        }
    };
    if seconds % (7 * 86_400) == 0 {
        plural(seconds / (7 * 86_400), "week")
    } else if seconds % 86_400 == 0 {
        plural(seconds / 86_400, "day")
    } else if seconds % 3600 == 0 {
        plural(seconds / 3600, "hour")
    } else {
        plural(seconds / 60, "minute")
    }
}

/// Writes a state change the way a transition records one, for a task this
/// module has just made.
pub(crate) fn record_state(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    from: &str,
    to: &str,
    note: &str,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "UPDATE tasks SET state = ?2, updated_at = unixepoch() WHERE id = ?1",
        params![task_id.to_string(), to],
    )?;
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, from_state, to_state, note, actor_kind, actor_id)
         VALUES (?1, 'state_changed', ?2, ?3, ?4, 'system', NULL)",
        params![task_id.to_string(), from, to, note],
    )?;
    Ok(())
}

pub(crate) fn note_on(
    transaction: &Transaction<'_>,
    task_id: TaskId,
    note: &str,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
         VALUES (?1, 'noted', ?2, 'system', NULL)",
        params![task_id.to_string(), note],
    )?;
    Ok(())
}

/// What a filed task needs from the task it comes from.
pub(crate) struct Origin {
    pub hive_id: HiveId,
    pub title: String,
    pub workspace: String,
    pub priority: TaskPriority,
    pub worker: Option<WorkerId>,
}

pub(crate) fn origin(
    transaction: &Transaction<'_>,
    task_id: TaskId,
) -> Result<Origin, TaskStoreError> {
    let (hive_id, title, workspace, priority, worker): (
        String,
        String,
        String,
        String,
        Option<String>,
    ) = transaction.query_row(
        // Filed on this Hive, for the worker who holds the task. Queen does
        // not take a task's work, so a task she holds files its check
        // unassigned, for her to route.
        "SELECT (SELECT hive_id FROM local_hive_identity WHERE singleton = 1),
                t.title, t.workspace, t.priority,
                (SELECT p.id FROM worker_profiles p
                 WHERE p.id = t.assigned_worker_id AND p.role != 'queen')
         FROM tasks t WHERE t.id = ?1",
        [task_id.to_string()],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )?;
    let integrity = |what: &str| TaskStoreError::IntegrityFailure(what.to_owned());
    Ok(Origin {
        hive_id: hive_id.parse().map_err(|_| integrity("hive id"))?,
        title,
        workspace,
        priority: priority.parse().map_err(|_| integrity("task priority"))?,
        worker: worker
            .map(|worker| worker.parse().map_err(|_| integrity("worker id")))
            .transpose()?,
    })
}

/// Keeps the check a handoff's Check line asks for with `checked` (ADR 0324).
/// Returns none when the task already has an open check that reads the same
/// thing, as after a handoff is sent back and made again.
pub(crate) fn keep(
    transaction: &Transaction<'_>,
    checked: TaskId,
    request: &CheckRequest,
) -> Result<Option<CheckId>, TaskStoreError> {
    let already: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM kept_checks
             WHERE checks_task_id = ?1 AND what = ?2 AND result IS NULL)",
        params![checked.to_string(), request.what],
        |row| row.get(0),
    )?;
    if already {
        return Ok(None);
    }
    let environment = request.environment.as_str();
    // Where others share the repository, the one who did the work keeps it
    // only for a reason (ADR 0282).
    let stays_with = match &request.stays_because {
        Some(_) => origin(transaction, checked)?.worker,
        None => None,
    };
    let id = CheckId::new();
    transaction.execute(
        "INSERT INTO kept_checks
             (id, checks_task_id, what, after_seconds, environment, pass_when, stays_with,
              stays_because, filed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, unixepoch())",
        params![
            id.to_string(),
            checked.to_string(),
            request.what,
            request.after_seconds,
            environment,
            request.pass_when,
            stays_with.map(|worker| worker.to_string()),
            stays_with.and(request.stays_because.as_deref()),
        ],
    )?;
    let when = if request.after_seconds == CHECK_AT_ONCE_SECONDS {
        format!("due at the {environment} deployment")
    } else {
        format!(
            "{} after the {environment} deployment",
            duration_words(request.after_seconds)
        )
    };
    note_on(
        transaction,
        checked,
        &format!(
            "Keeps check {id}: {what}, {when}. Passes when: {pass_when}",
            what = request.what,
            pass_when = request.pass_when,
        ),
    )?;
    start_if_already_deployed(transaction, id, checked, request)?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(Some(id))
}

/// Starts a just-kept check's clock at the earliest deployment already
/// recorded on `checked` that it names, when the handoff came after it: the
/// change has been live there since then (ADR 0232).
fn start_if_already_deployed(
    transaction: &Transaction<'_>,
    check: CheckId,
    checked: TaskId,
    request: &CheckRequest,
) -> Result<(), TaskStoreError> {
    let recorded: Vec<(String, i64, bool)> = {
        let mut statement = transaction.prepare(
            "SELECT environment, deployed_at, delivers_whole_task FROM task_deployments
             WHERE task_id = ?1 ORDER BY deployed_at LIMIT 64",
        )?;
        statement
            .query_map([checked.to_string()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<Result<_, _>>()?
    };
    let named = recorded.into_iter().find(|(environment, _, whole)| {
        request.environment.started_by(
            environment,
            swarm_domain::deployment_completes_task(environment, *whole),
        )
    });
    if let Some((_, deployed_at, _)) = named {
        start(transaction, &check.to_string(), deployed_at)?;
    }
    Ok(())
}

/// An open check on a task, as the clocks read it.
struct OpenCheck {
    id: String,
    environment: CheckEnvironment,
}

fn open_checks(
    transaction: &Transaction<'_>,
    checked: TaskId,
    which: &str,
) -> Result<Vec<OpenCheck>, TaskStoreError> {
    let rows = transaction
        .prepare(&format!(
            "SELECT id, environment FROM kept_checks
             WHERE checks_task_id = ?1 AND result IS NULL AND {which} ORDER BY filed_at, id"
        ))?
        .query_map([checked.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(String, String)>, _>>()?;
    rows.into_iter()
        .map(|(id, environment)| {
            Ok(OpenCheck {
                id,
                environment: CheckEnvironment::parse(&environment)
                    .ok_or_else(|| TaskStoreError::IntegrityFailure("check environment".into()))?,
            })
        })
        .collect()
}

/// Starts the clock of every open check on `checked` that a deployment just
/// recorded on it names (ADR 0222), or moves a running one back to it when the
/// change went live before that clock started (ADR 0232).
pub(crate) fn start_clocks(
    transaction: &Transaction<'_>,
    checked: TaskId,
    environment: &str,
    completes_task: bool,
    deployed_at: i64,
) -> Result<(), TaskStoreError> {
    for check in open_checks(transaction, checked, "1")? {
        if !check.environment.started_by(environment, completes_task) {
            continue;
        }
        if let Some((from, to)) = start(transaction, &check.id, deployed_at)? {
            note_on(
                transaction,
                checked,
                &format!(
                    "Check {} is now due {} rather than {}: a deployment recorded on this task \
                     went live before its clock started (ADR 0232).",
                    check.id,
                    utc_minute(to),
                    utc_minute(from),
                ),
            )?;
        }
    }
    Ok(())
}

/// Settles the checks on `checked` that no deployment has started, as it
/// closes (ADR 0261). Nothing else would: its deployment was what they waited
/// for, and a closed task has none coming.
///
/// Completed, each counts from `at`. The work may have shipped without a
/// deployment record, as a write to production data does, and the check is what
/// reads whether it did. A deployment recorded later with an earlier go-live
/// moves the clock back (ADR 0232). Abandoned, nothing shipped, so each one
/// still waiting is dropped with it.
///
/// ⚠️ NOT A REFUSAL AT THE HANDOFF, which cannot tell. In all 26 cases measured
/// the worker reported that its task had no commits after handing it off.
pub(crate) fn settle_closed(
    transaction: &Transaction<'_>,
    checked: TaskId,
    closed_as: TaskState,
    at: i64,
) -> Result<(), TaskStoreError> {
    for check in open_checks(transaction, checked, "started_at IS NULL")? {
        let environment = check.environment.as_str();
        if closed_as == TaskState::Abandoned {
            transaction.execute(
                "UPDATE kept_checks SET result = 'dropped', closed_at = ?2, reading = ?3
                 WHERE id = ?1",
                params![
                    check.id,
                    at,
                    format!(
                        "Its task was abandoned before any {environment} deployment, so there \
                         is nothing to check (ADR 0261)."
                    )
                ],
            )?;
            continue;
        }
        start(transaction, &check.id, at)?;
        note_on(
            transaction,
            checked,
            &format!(
                "Closed with no {environment} deployment recorded on it, so check {} counts from \
                 {} (ADR 0261). If the change went live earlier, record that deployment here with \
                 its deployed_at, and the clock moves back to it.",
                check.id,
                utc_minute(at),
            ),
        )?;
    }
    Ok(())
}

/// Starts one check's clock: due its After from the deployment.
///
/// A clock already running moves EARLIER when the change went live before it
/// started, and never later (ADR 0232). Recording a deployment is not the
/// deployment: on 2026-12-08 five were recorded 14 to 40 hours after their
/// changes went live, and every clock started at the recording. A check that
/// was put back to be read later keeps that date. Returns the due time it
/// moved from and to, when a running clock moved.
fn start(
    transaction: &Transaction<'_>,
    check: &str,
    deployed_at: i64,
) -> Result<Option<(i64, i64)>, TaskStoreError> {
    let due = |transaction: &Transaction<'_>| -> Result<Option<i64>, TaskStoreError> {
        Ok(transaction
            .query_row(
                "SELECT due_at FROM kept_checks WHERE id = ?1",
                [check],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    };
    let before = due(transaction)?;
    let started = transaction.execute(
        "UPDATE kept_checks SET started_at = ?2,
             due_at = CASE WHEN due_at IS NULL OR due_at = started_at + after_seconds
                           THEN ?2 + after_seconds ELSE due_at END
         WHERE id = ?1 AND result IS NULL AND (started_at IS NULL OR started_at > ?2)",
        params![check, deployed_at],
    )?;
    if started == 0 {
        return Ok(None);
    }
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(before
        .zip(due(transaction)?)
        .filter(|(from, to)| from != to))
}

pub(crate) fn utc_minute(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or_else(
        || at.to_string(),
        |at| at.format("%Y-%m-%d %H:%MZ").to_string(),
    )
}

#[cfg(test)]
#[path = "task_checks_tests.rs"]
mod tests;
