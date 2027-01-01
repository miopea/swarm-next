//! A task that only waits to see something happen once closes into a check
//! kept with the finished task whose work it watches (ADR 0359).
//!
//! A handoff's Check line is written by the worker that hands the work in, so
//! nothing could add one once that task had closed. What was left to see
//! became a task of its own, blocked for weeks. Queen closes such a task as
//! given up, and its note carries the check.
//!
//! The check has a date, not a deployment to wait for: the work it reads has
//! shipped. From then on it is a kept check like any other (ADR 0324).

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{
    CHECK_AT_ONCE_SECONDS, CheckEnvironment, CheckId, DatedCheckRequest, TaskId, TaskState,
    WorkerId,
};

use crate::{
    TaskStoreError,
    shared_tasks::sharer,
    task_checks::{note_on, utc_minute},
};

/// A check a closing keeps, with everything it names found.
pub(crate) struct KeptCheck {
    request: DatedCheckRequest,
    /// The one worker that reads it, and what only they have.
    reader: Option<(WorkerId, String)>,
}

fn refused(why: impl Into<String>) -> TaskStoreError {
    TaskStoreError::InvalidCheck(why.into())
}

/// Reads the check `task` closes into, if its closing's note names one, and
/// refuses one that would lose something: work that was built, an answer
/// somebody owes, or work that waits for this task.
pub(crate) fn read_closing(
    transaction: &Transaction<'_>,
    task: TaskId,
    current: TaskState,
    note: &str,
    now: i64,
) -> Result<Option<KeptCheck>, TaskStoreError> {
    let Some(request) = swarm_domain::parse_dated_check(note, now)
        .map_err(|error| refused(format!("{} (ADR 0359)", error.message())))?
    else {
        return Ok(None);
    };
    ensure_only_waiting(transaction, task, current)?;
    ensure_finished(transaction, task, &request)?;
    let reader = request
        .stays_with
        .as_ref()
        .map(|(name, why)| Ok::<_, TaskStoreError>((reader_named(transaction, name)?, why.clone())))
        .transpose()?;
    Ok(Some(KeptCheck { request, reader }))
}

/// Removing a task is not closing it into a check: the record would go with
/// it, so the same note there is refused rather than half done.
pub(crate) fn refuse_on_removal(reason: &str) -> Result<(), TaskStoreError> {
    let names_one = reason.lines().any(|line| {
        crate::queen_sources::value(line.trim(), swarm_domain::KEPT_CHECK_LABEL).is_some()
    });
    if names_one {
        return Err(refused(
            "Removing a task keeps no check. Move it to Abandoned with this note instead, with \
             swarm_transition_task (ADR 0359).",
        ));
    }
    Ok(())
}

fn ensure_only_waiting(
    transaction: &Transaction<'_>,
    task: TaskId,
    current: TaskState,
) -> Result<(), TaskStoreError> {
    if !matches!(
        current,
        TaskState::Draft | TaskState::Ready | TaskState::Blocked
    ) {
        return Err(refused(format!(
            "This task is {current}, so somebody has it in hand. Only work that is waiting closes \
             into a check; its worker writes a Check line on its handoff instead (ADR 0359)."
        )));
    }
    let (built, asked, waited_for): (bool, bool, Option<String>) = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_commits WHERE task_id = ?1)
                  OR EXISTS (SELECT 1 FROM task_deployments WHERE task_id = ?1),
                EXISTS (SELECT 1 FROM task_decision_membership m
                        JOIN decision_requests d ON d.id = m.decision_id
                        WHERE m.task_id = ?1 AND d.state = 'pending'),
                (SELECT p.task_id FROM task_prerequisites p JOIN tasks w ON w.id = p.task_id
                 WHERE p.prerequisite_id = ?1 AND w.removed_at IS NULL
                   AND w.state NOT IN ('completed','abandoned') LIMIT 1)",
        [task.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if built {
        return Err(refused(
            "This task has commits or a deployment recorded, so it is more than a check. It \
             completes on that evidence (ADR 0359).",
        ));
    }
    if asked {
        return Err(refused(
            "A card on this task still waits for an answer, which would lead nowhere. Withdraw it \
             or wait for its answer first (ADR 0359).",
        ));
    }
    if let Some(waiting) = waited_for {
        return Err(refused(format!(
            "Task {waiting} waits for this one, so it cannot close into a check: a check lets \
             nothing go on (ADR 0359)."
        )));
    }
    Ok(())
}

fn ensure_finished(
    transaction: &Transaction<'_>,
    task: TaskId,
    request: &DatedCheckRequest,
) -> Result<(), TaskStoreError> {
    let checked = request.checks_task_id;
    let found: Option<(String, Option<String>)> = transaction
        .query_row(
            "SELECT done.state, (SELECT c.id FROM kept_checks c
                 WHERE c.checks_task_id = done.id AND c.what = ?3 AND c.result IS NULL LIMIT 1)
             FROM tasks done JOIN tasks task ON task.id = ?2
             WHERE done.id = ?1 AND done.removed_at IS NULL AND done.hive_id = task.hive_id",
            params![checked.to_string(), task.to_string(), request.what],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((state, already)) = found else {
        return Err(refused(format!(
            "Task {checked} is not on this board (ADR 0359)."
        )));
    };
    if state != "completed" {
        return Err(refused(format!(
            "Task {checked} is {state}, not completed. Name the finished task whose work this \
             watches: a check is kept with work that is done (ADR 0359)."
        )));
    }
    if let Some(check) = already {
        return Err(refused(format!(
            "Task {checked} already keeps check {check}, which reads the same thing. Close this \
             one as \"Carried by: {checked}\" (ADR 0359)."
        )));
    }
    Ok(())
}

/// The worker `name` names, who must be one a check can be given to.
fn reader_named(transaction: &Transaction<'_>, name: &str) -> Result<WorkerId, TaskStoreError> {
    let found: Vec<String> = transaction
        .prepare(concat!(
            "SELECT reader.id FROM worker_profiles reader
             WHERE reader.name = ?1 COLLATE NOCASE AND ",
            sharer!("reader"),
            " LIMIT 2"
        ))?
        .query_map([name], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    match found.as_slice() {
        [only] => only
            .parse()
            .map_err(|_| TaskStoreError::IntegrityFailure("worker id".to_owned())),
        _ => Err(refused(format!(
            "\"Stays with {name}:\" names no one worker that can be given a check. \
             swarm_list_workers has the names; one in no repository cannot take one (ADR 0359)."
        ))),
    }
}

/// Keeps the check with the finished task, and says on both where it went.
pub(crate) fn keep(
    transaction: &Transaction<'_>,
    task: TaskId,
    kept: &KeptCheck,
    now: i64,
) -> Result<(), TaskStoreError> {
    let KeptCheck { request, reader } = kept;
    let checked = request.checks_task_id;
    let id = CheckId::new();
    // ⚠️ AFTER IS 0 THOUGH IT IS DUE LATER, like a check put back to be read
    // later: a clock only moves to a deployment while due_at is its start plus
    // its After, and this date was chosen, not counted from one.
    transaction.execute(
        "INSERT INTO kept_checks
             (id, checks_task_id, what, after_seconds, environment, pass_when, stays_with,
              stays_because, filed_at, started_at, due_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10)",
        params![
            id.to_string(),
            checked.to_string(),
            request.what,
            CHECK_AT_ONCE_SECONDS,
            CheckEnvironment::Production.as_str(),
            request.pass_when,
            reader.as_ref().map(|(worker, _)| worker.to_string()),
            reader.as_ref().map(|(_, why)| why),
            now,
            request.due_at,
        ],
    )?;
    let due = utc_minute(request.due_at);
    note_on(
        transaction,
        checked,
        &format!(
            "Keeps check {id}: {what}, due {due}. Passes when: {pass_when}\nIt was task {task}, \
             which only waited to see this and closed into it (ADR 0359).",
            what = request.what,
            pass_when = request.pass_when,
        ),
    )?;
    note_on(
        transaction,
        task,
        &format!(
            "Nothing was given up: this is check {id} on task {checked} now, due {due}, and Swarm \
             gives it to a free worker then (ADR 0359)."
        ),
    )
}

#[cfg(test)]
#[path = "waiting_checks_tests.rs"]
mod tests;
