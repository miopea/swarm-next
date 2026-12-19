//! What came of a follow-up check, written on the task it reads (ADR 0324).
//!
//! Whoever read it answers. A pass is a line on the finished task, and a fail
//! files one task, with what was read. One that cannot be read yet comes back
//! at a time, and one that takes more than a read becomes one task that says
//! what it needs. Nothing else comes of a check.

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use swarm_domain::{
    CHECK_AT_ONCE_SECONDS, CheckAnswer, CheckId, CheckReport, CheckResult, EarlyPass, TaskCheck,
    TaskId, TaskPriority, WorkerId,
};

use crate::{
    ControlRoomEventKind, MAX_TASK_DESCRIPTION_BYTES, MAX_TASK_TITLE_BYTES, TaskStore,
    TaskStoreError,
    check_hand_outs::{self, HandOutEnd},
    insert_control_room_event, insert_draft,
    ready_routing::home_repository,
    shared_tasks::sharer,
    task_checks::{
        clip, duration_words, kept_check_json, note_on, origin, record_state, utc_minute,
    },
};

/// How many open checks one listing reads.
const MAX_OPEN_CHECKS: usize = 1024;

fn refused(why: impl Into<String>) -> TaskStoreError {
    TaskStoreError::InvalidCheck(why.into())
}

/// The check `id` names, if there is one.
pub(crate) fn read_check(
    connection: &Connection,
    id: CheckId,
) -> Result<Option<TaskCheck>, TaskStoreError> {
    connection
        .query_row(
            concat!(
                "SELECT ",
                kept_check_json!(),
                " FROM kept_checks c WHERE c.id = ?1"
            ),
            [id.to_string()],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .map(|json| parse_check(&json))
        .transpose()
}

fn parse_check(json: &str) -> Result<TaskCheck, TaskStoreError> {
    serde_json::from_str(json)
        .map_err(|error| TaskStoreError::IntegrityFailure(format!("a kept check: {error}")))
}

/// Who is answering, and whether they may.
struct Reader {
    name: String,
    queen: bool,
    /// Whether the check is theirs to answer: given to them, on work they did,
    /// or of the repository they work in.
    may_answer: bool,
}

fn reader(
    transaction: &Transaction<'_>,
    check: &TaskCheck,
    worker: WorkerId,
) -> Result<Reader, TaskStoreError> {
    transaction
        .query_row(
            concat!(
                "SELECT reader.name, reader.role = 'queen',
                        t.assigned_worker_id IS reader.id
                        OR EXISTS (SELECT 1 FROM check_hand_outs hand
                                   WHERE hand.check_id = ?2 AND hand.worker_id = reader.id
                                     AND hand.ended_at IS NULL)
                        OR (",
                sharer!("reader"),
                " AND reader.repository = ",
                home_repository!("t.workspace"),
                ")
                 FROM worker_profiles reader JOIN tasks t ON t.id = ?3
                 WHERE reader.id = ?1"
            ),
            params![
                worker.to_string(),
                check.id.to_string(),
                check.checks_task_id.to_string()
            ],
            |row| {
                Ok(Reader {
                    name: row.get(0)?,
                    queen: row.get(1)?,
                    may_answer: row.get(2)?,
                })
            },
        )
        .optional()?
        .ok_or(TaskStoreError::WorkerNotFound)
}

/// What the operator chose on the card an early pass cites (ADR 0235): their
/// resolved answer on a card on the checked task, not superseded, and not a
/// command card Queen granted. The same test a date hold's decision source
/// meets (ADR 0223).
fn operators_early_answer(
    transaction: &Transaction<'_>,
    checked: TaskId,
    decision: &str,
) -> Result<String, TaskStoreError> {
    let found: Option<(Option<String>, Option<String>)> = transaction
        .query_row(
            "SELECT d.resolution_action, d.resolution_answers FROM decision_requests d
             JOIN task_decision_membership m ON m.decision_id = d.id AND m.task_id = ?2
             WHERE d.id = ?1 AND d.state = 'resolved'
               AND d.granted_by_queen IS NULL AND d.superseded_by IS NULL",
            params![decision, checked.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((action, answers)) = found else {
        return Err(refused(format!(
            "Decision {decision} is not the operator's resolved answer on a card on task \
             {checked}. Ask them there whether the check has read enough to pass now, and cite \
             their answer once they give it (ADR 0235)."
        )));
    };
    let chosen = answers
        .and_then(|text| {
            serde_json::from_str::<std::collections::BTreeMap<String, Vec<String>>>(&text).ok()
        })
        .map(|picked| {
            picked
                .into_values()
                .flatten()
                .collect::<Vec<_>>()
                .join("; ")
        })
        .filter(|picked| !picked.is_empty())
        .or(action)
        .unwrap_or_default();
    Ok(clip(&chosen, 300))
}

/// What the finished task's line says about a check answered before it was
/// due: nothing when it was due.
///
/// A fix is not judged a pass before it has run as long as its check says,
/// with two exceptions: a bar that is a count read at one moment (ADR 0233),
/// and the operator's answer on a card (ADR 0235). A fail needs neither, since
/// a bar that has broken cannot pass.
fn early_words(
    transaction: &Transaction<'_>,
    check: &TaskCheck,
    due_at: i64,
    answer: &CheckAnswer,
    now: i64,
) -> Result<String, TaskStoreError> {
    if due_at <= now {
        return Ok(String::new());
    }
    let due = utc_minute(due_at);
    match answer {
        CheckAnswer::Fail => Ok(format!(
            " Answered before it was due at {due}: a bar that has broken cannot pass (ADR 0235)."
        )),
        CheckAnswer::Pass {
            early: Some(EarlyPass::Count),
        } => {
            transaction.execute(
                "UPDATE kept_checks SET after_seconds = ?2, due_at = started_at WHERE id = ?1",
                params![check.id.to_string(), CHECK_AT_ONCE_SECONDS],
            )?;
            Ok(format!(
                " Answered before it was due at {due}: its bar is a count read at one moment \
                 (ADR 0233)."
            ))
        }
        CheckAnswer::Pass {
            early: Some(EarlyPass::Operator(decision)),
        } => {
            let chosen = operators_early_answer(transaction, check.checks_task_id, decision)?;
            Ok(format!(
                " Answered before it was due at {due}, on the operator's answer to decision \
                 {decision}: \"{chosen}\" (ADR 0235)."
            ))
        }
        CheckAnswer::Pass { early: None } => Err(refused(format!(
            "This check is not due for another {}: a fix is judged a pass once it has run as \
             long as its check says. A fail can be answered now. If its bar is a count read at \
             one moment, say so with early \"at once\". To pass it now, ask the operator on a \
             card on task {} whether it has read enough, and cite the answer with early \
             \"decision <its full id>\" (ADR 0235).",
            duration_words(((due_at - now + 3599) / 3600).max(1) * 3600),
            check.checks_task_id,
        ))),
        CheckAnswer::Later { .. } | CheckAnswer::NeedsWork | CheckAnswer::Dropped => {
            Ok(String::new())
        }
    }
}

/// Files the one task a check may leave behind: what its failure found, or
/// what it takes to read it. Ready and held by nobody, so its repository's
/// workers take it like any other work.
fn file_task(
    transaction: &Transaction<'_>,
    check: &TaskCheck,
    title: &str,
    opening: &str,
    read: &str,
    priority: Option<TaskPriority>,
    why: &str,
) -> Result<TaskId, TaskStoreError> {
    let origin = origin(transaction, check.checks_task_id)?;
    let description = format!(
        "{opening}\n\nCheck: {what}\nPass when: {pass_when}\n\n{read}",
        what = check.what,
        pass_when = check.pass_when,
    );
    let id = insert_draft(
        transaction,
        origin.hive_id,
        &clip(title, MAX_TASK_TITLE_BYTES),
        &clip(&description, MAX_TASK_DESCRIPTION_BYTES),
        priority.unwrap_or(origin.priority),
        &origin.workspace,
        &swarm_domain::TaskActivityActor::system(),
    )?;
    record_state(transaction, id, "draft", "ready", why)?;
    Ok(id)
}

/// Turns an open check into the one task that says what it needs.
pub(crate) fn turn_into_task(
    transaction: &Transaction<'_>,
    check: &TaskCheck,
    needs: &str,
    by: Option<WorkerId>,
    now: i64,
) -> Result<TaskId, TaskStoreError> {
    let title = &check.checks_task_title;
    let checked = check.checks_task_id;
    let stays: Option<(String, String)> = transaction
        .query_row(
            "SELECT w.name, c.stays_because FROM kept_checks c
             JOIN worker_profiles w ON w.id = c.stays_with
             WHERE c.id = ?1 AND c.stays_because IS NOT NULL",
            [check.id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let stays = stays
        .map(|(worker, why)| format!("\n\nIts handoff kept it with {worker}: {why}"))
        .unwrap_or_default();
    let id = file_task(
        transaction,
        check,
        &format!("Finish the check on: {title}"),
        &format!(
            "The check on \"{title}\" (task {checked}) takes more than a read. Do what it needs, \
             read it, and hand this in with what you read. If its bar is missed, file what is \
             left to fix."
        ),
        &format!("What it needs: {needs}{stays}"),
        Some(TaskPriority::Normal),
        &format!(
            "Filed because check {} takes more than a read (ADR 0324).",
            check.id
        ),
    )?;
    close(
        transaction,
        check,
        CheckResult::Task,
        needs,
        by,
        Some(id),
        now,
    )?;
    note_on(
        transaction,
        checked,
        &format!(
            "Check {} takes more than a read, so it is task {id} now. What it needs: {needs}",
            check.id
        ),
    )?;
    Ok(id)
}

fn close(
    transaction: &Transaction<'_>,
    check: &TaskCheck,
    result: CheckResult,
    reading: &str,
    by: Option<WorkerId>,
    follow_up: Option<TaskId>,
    now: i64,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "UPDATE kept_checks SET result = ?2, reading = ?3, closed_at = ?4, closed_by = ?5,
             follow_up_task_id = ?6
         WHERE id = ?1",
        params![
            check.id.to_string(),
            result.as_str(),
            reading,
            now,
            by.map(|worker| worker.to_string()),
            follow_up.map(|task| task.to_string()),
        ],
    )?;
    check_hand_outs::end_for_check(transaction, check.id, HandOutEnd::Answered, now)
}

impl TaskStore {
    /// The checks still to be read, soonest due first and those waiting for
    /// their deployment last: the Hive's, or with `reader` the ones that worker
    /// may be given, which are its repository's and any it has in hand.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable or a row does not
    /// read.
    pub fn open_checks(&self, reader: Option<WorkerId>) -> Result<Vec<TaskCheck>, TaskStoreError> {
        let connection = self.connection()?;
        let rows = connection
            .prepare(concat!(
                "SELECT ",
                kept_check_json!(),
                " FROM kept_checks c JOIN tasks t ON t.id = c.checks_task_id
                 WHERE c.result IS NULL AND t.removed_at IS NULL
                   AND (?1 IS NULL
                     OR EXISTS (SELECT 1 FROM check_hand_outs hand WHERE hand.check_id = c.id
                                  AND hand.worker_id = ?1 AND hand.ended_at IS NULL)
                     OR (SELECT reader.repository FROM worker_profiles reader
                         WHERE reader.id = ?1) = ",
                home_repository!("t.workspace"),
                ")
                 ORDER BY c.due_at IS NULL, c.due_at, c.filed_at, c.id LIMIT ?2"
            ))?
            .query_map(
                params![reader.map(|worker| worker.to_string()), MAX_OPEN_CHECKS],
                |row| row.get(0),
            )?
            .collect::<Result<Vec<String>, _>>()?;
        rows.iter().map(|json| parse_check(json)).collect()
    }

    /// Records what `worker` answers about a check, on the task it reads
    /// (ADR 0324). The first answer stands.
    ///
    /// # Errors
    /// Refuses a check that is not there, already answered, not yet started, or
    /// another repository's; an answer the rules of a check do not allow; and a
    /// drop by anyone but Queen. Returns persistence errors otherwise.
    pub fn record_check_result(
        &self,
        id: CheckId,
        worker: WorkerId,
        report: &CheckReport,
        now: i64,
    ) -> Result<TaskCheck, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let check = read_check(&transaction, id)?.ok_or_else(|| {
            refused(format!(
                "No check has the id {id}. swarm_list_checks gives each one's."
            ))
        })?;
        if let Some(result) = check.result {
            return Err(refused(format!(
                "This check was already answered: {}. Its line is on task {}.",
                result.as_str(),
                check.checks_task_id
            )));
        }
        let reader = reader(&transaction, &check, worker)?;
        if !reader.queen && !reader.may_answer {
            return Err(refused(
                "This check is of a repository you do not work in, so its own workers answer it.",
            ));
        }
        report
            .confirm(&check.pass_when, now)
            .map_err(|error| refused(error.message(&check.pass_when)))?;
        let read = report.read.trim();
        answer(
            &transaction,
            &check,
            &reader,
            worker,
            &report.answer,
            read,
            now,
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        let answered = read_check(&transaction, id)?
            .ok_or_else(|| TaskStoreError::IntegrityFailure("an answered check".into()))?;
        transaction.commit()?;
        Ok(answered)
    }
}

/// Closes a check nothing is left to read of, which is Queen's to say.
fn dropped(
    transaction: &Transaction<'_>,
    check: &TaskCheck,
    reader: &Reader,
    worker: WorkerId,
    read: &str,
    now: i64,
) -> Result<(), TaskStoreError> {
    if !reader.queen {
        return Err(refused(
            "Only Queen drops a check. Tell her why nothing is left to read, or answer it with \
             what you read.",
        ));
    }
    close(
        transaction,
        check,
        CheckResult::Dropped,
        read,
        Some(worker),
        None,
        now,
    )?;
    note_on(
        transaction,
        check.checks_task_id,
        &format!("Check {} dropped by {}: {read}", check.id, reader.name),
    )
}

fn answer(
    transaction: &Transaction<'_>,
    check: &TaskCheck,
    reader: &Reader,
    worker: WorkerId,
    answer: &CheckAnswer,
    read: &str,
    now: i64,
) -> Result<(), TaskStoreError> {
    let checked = check.checks_task_id;
    let (id, name, what, bar) = (check.id, &reader.name, &check.what, &check.pass_when);
    if matches!(answer, CheckAnswer::Dropped) {
        return dropped(transaction, check, reader, worker, read, now);
    }
    let Some(due_at) = check.due_at else {
        return Err(refused(format!(
            "This check has not started: it waits for the {} deployment of task {checked}, and \
             Swarm gives it to a worker when it is due.",
            check.environment.as_str()
        )));
    };
    let early = early_words(transaction, check, due_at, answer, now)?;
    match answer {
        CheckAnswer::Pass { .. } => {
            close(
                transaction,
                check,
                CheckResult::Pass,
                read,
                Some(worker),
                None,
                now,
            )?;
            note_on(
                transaction,
                checked,
                &format!(
                    "Check {id} passed, read by {name}: {what}\nRead: {read}\nPass when: {bar}{early}"
                ),
            )
        }
        CheckAnswer::Fail => {
            let title = &check.checks_task_title;
            let follow_up = file_task(
                transaction,
                check,
                &format!("Follow-up: {title} failed its check"),
                &format!(
                    "The check on \"{title}\" (task {checked}) failed, so that work did not do \
                     what it was for. Find out why and fix it."
                ),
                &format!("What {name} read: {read}"),
                None,
                &format!("Filed because check {id} failed (ADR 0222)."),
            )?;
            close(
                transaction,
                check,
                CheckResult::Fail,
                read,
                Some(worker),
                Some(follow_up),
                now,
            )?;
            note_on(
                transaction,
                checked,
                &format!(
                    "Check {id} failed, read by {name}: {what}\nRead: {read}\nPass when: {bar}{early}\n\
                     Filed follow-up {follow_up}."
                ),
            )
        }
        CheckAnswer::Later { again_at } => {
            transaction.execute(
                "UPDATE kept_checks SET due_at = ?2, reading = ?3 WHERE id = ?1",
                params![id.to_string(), again_at, read],
            )?;
            check_hand_outs::end_for_check(transaction, id, HandOutEnd::Answered, now)?;
            note_on(
                transaction,
                checked,
                &format!(
                    "Check {id} comes back {}, put back by {name}: {read}",
                    utc_minute(*again_at)
                ),
            )
        }
        CheckAnswer::NeedsWork => {
            turn_into_task(transaction, check, read, Some(worker), now).map(|_| ())
        }
        CheckAnswer::Dropped => Ok(()),
    }
}
