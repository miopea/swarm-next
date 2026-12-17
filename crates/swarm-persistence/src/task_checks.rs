//! Check tasks' storage (ADR 0222): one filed from a handoff's Check line, its
//! clock started by the deployment it names, and how it came out.
//!
//! A Check task is an ordinary task for the worker who finished the work. It
//! waits Blocked with no date until the deployment is recorded, then on a
//! date wait for the deployment plus its After, so the return-at-a-date path
//! hands it back. Where several workers share the repository it then goes to
//! any of them, unless it says what only the first one has (ADR 0282). Its own
//! handoff closes it: Swarm records the result and an empty commit report, and
//! the sweep that settles work which built nothing completes it. A failed check
//! also files a follow-up for the worker that read it.
//!
//! A check whose bar is a count read at one moment is due at its deployment
//! (ADR 0233): filed so with "After: at once", or handed in early by restating
//! its After that way. A fail is handed in once the check has started, and a
//! pass before its time cites the operator's answer on a card on the Check
//! (ADR 0235).
//!
//! A check whose task closes with no deployment that starts it counts from the
//! closing (ADR 0261), so none waits on a task that will never be deployed.

use rusqlite::{OptionalExtension as _, Transaction, params};
use swarm_domain::{
    CHECK_AT_ONCE_SECONDS, CheckEnvironment, CheckRequest, CheckResult, HiveId, TaskActivityActor,
    TaskId, TaskPriority, WorkerId,
};

use crate::{
    ControlRoomEventKind, MAX_TASK_TITLE_BYTES, TaskStoreError, assign_task_within,
    insert_control_room_event, insert_draft, task_waits::wait_block_entry,
};

/// The longest a wait's needs may be.
const MAX_WAIT_NEEDS_CHARS: usize = 1000;

/// Whether the check of the task aliased `$task` still holds it at `$now`:
/// no result yet, and its deployment not yet recorded or its time not yet
/// come (ADR 0222). One definition for the board's lane, the held flag behind
/// the next move, and the blocked-work alarms, so a due check is no longer
/// held by any of them.
macro_rules! check_holds {
    ($task:literal, $now:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM task_checks held_check WHERE held_check.task_id = ",
            $task,
            ".id AND held_check.result IS NULL
               AND (held_check.due_at IS NULL OR held_check.due_at > ",
            $now,
            "))"
        )
    };
}
pub(crate) use check_holds;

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

/// The check a Check task carries.
pub(crate) struct CarriedCheck {
    pub(crate) pass_when: String,
    pub(crate) environment: CheckEnvironment,
    pub(crate) due_at: Option<i64>,
    /// Whether its result is recorded.
    pub(crate) closed: bool,
}

impl CarriedCheck {
    /// Whether it still holds its task at `now`, as `check_holds!` reads it:
    /// no result yet, and its time not yet come (ADR 0225).
    pub(crate) fn holds(&self, now: i64) -> bool {
        !self.closed && self.due_at.is_none_or(|due| due > now)
    }
}

/// The check `task_id` carries, if it is a Check task.
pub(crate) fn carried_check(
    transaction: &Transaction<'_>,
    task_id: TaskId,
) -> Result<Option<CarriedCheck>, TaskStoreError> {
    let row: Option<(String, String, Option<i64>, bool)> = transaction
        .query_row(
            "SELECT pass_when, environment, due_at, result IS NOT NULL FROM task_checks
             WHERE task_id = ?1",
            [task_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    row.map(|(pass_when, environment, due_at, closed)| {
        Ok(CarriedCheck {
            pass_when,
            environment: CheckEnvironment::parse(&environment)
                .ok_or_else(|| TaskStoreError::IntegrityFailure("check environment".into()))?,
            due_at,
            closed,
        })
    })
    .transpose()
}

/// What a move's handoff says about checks.
#[derive(Default)]
pub(crate) struct CheckHandoff {
    /// The Check line a finished task's handoff carries.
    pub(crate) line: Option<CheckRequest>,
    /// The result a Check task's own handoff gives.
    pub(crate) result: Option<CheckResult>,
    /// Why that handoff came before the check was due, when it did.
    pub(crate) early: Option<EarlyHandIn>,
}

/// Why a Check task was handed in before it was due.
pub(crate) enum EarlyHandIn {
    /// Its After was restated as at once, because its bar is a count read at
    /// one moment (ADR 0233).
    Count,
    /// A fail: a bar that has broken cannot pass (ADR 0235).
    Failed,
    /// A pass on the operator's answer to a card on the Check (ADR 0235).
    /// `answer` is what they chose, filled in once the card is confirmed.
    Operator { decision: String, answer: String },
}

/// Reads what a move to Review or Awaiting release says about checks
/// (ADR 0222): the Check line a finished task's handoff carries, or the
/// result a Check task's own handoff gives.
///
/// A Check task hands in its result by moving to Review, once it has started.
/// A pass waits until it is due, since a fix is not judged before it has run,
/// with two exceptions: a bar that is a count read at one moment, restated as
/// "at once from the <its> deployment" (ADR 0233), and the operator's answer
/// on a card on the Check, cited on an "Early:" line (ADR 0235). A fail needs
/// neither, since a bar that has broken cannot pass (ADR 0235). One already
/// closed is not read again: its handoff quotes its own Pass when line, which
/// is not a new Check.
pub(crate) fn read_handoff(
    target: swarm_domain::TaskState,
    note: &str,
    carried: Option<&CarriedCheck>,
    now: i64,
) -> Result<CheckHandoff, TaskStoreError> {
    use swarm_domain::TaskState;
    if !matches!(target, TaskState::Review | TaskState::AwaitingRelease) {
        return Ok(CheckHandoff::default());
    }
    let Some(check) = carried else {
        let line = swarm_domain::parse_check_line(note)
            .map_err(|error| TaskStoreError::InvalidCheck(error.message()))?;
        return Ok(CheckHandoff {
            line,
            ..CheckHandoff::default()
        });
    };
    if check.closed {
        return Ok(CheckHandoff::default());
    }
    if target != TaskState::Review {
        return Err(TaskStoreError::InvalidCheck(format!(
            "A Check task closes on its result, by moving to Review with:\n{}",
            swarm_domain::CHECK_RESULT_FORM
        )));
    }
    let environment = check.environment.as_str();
    let result = || {
        swarm_domain::parse_check_result(note, &check.pass_when)
            .map_err(|error| TaskStoreError::InvalidCheck(error.message(&check.pass_when)))
    };
    match check.due_at {
        None => Err(TaskStoreError::InvalidCheck(format!(
            "This check has not started: it waits for the {environment} deployment of the work \
             it checks, and comes back to you when it is due."
        ))),
        Some(due) if due > now => match swarm_domain::restated_after(note) {
            Some(Ok((CHECK_AT_ONCE_SECONDS, restated))) if restated == check.environment => {
                Ok(CheckHandoff {
                    result: Some(result()?),
                    early: Some(EarlyHandIn::Count),
                    ..CheckHandoff::default()
                })
            }
            Some(Ok((CHECK_AT_ONCE_SECONDS, _))) => Err(TaskStoreError::InvalidCheck(format!(
                "This check counts from the {environment} deployment of the work it checks. \
                 Restate it as \"After: at once from the {environment} deployment\"."
            ))),
            _ => before_due(result()?, note, environment, due - now),
        },
        Some(_) => Ok(CheckHandoff {
            result: Some(result()?),
            ..CheckHandoff::default()
        }),
    }
}

/// A Check task's result handed in `left` seconds before it is due, with no
/// restated After (ADR 0235): a fail is read now, and a pass only on the
/// operator's answer an "Early:" line cites.
fn before_due(
    result: CheckResult,
    note: &str,
    environment: &str,
    left: i64,
) -> Result<CheckHandoff, TaskStoreError> {
    let early = match (result, swarm_domain::early_pass_decision(note)) {
        (CheckResult::Fail, _) => EarlyHandIn::Failed,
        (CheckResult::Pass, Some(Ok(decision))) => EarlyHandIn::Operator {
            decision,
            answer: String::new(),
        },
        (CheckResult::Pass, Some(Err(_))) => {
            return Err(TaskStoreError::InvalidCheck(format!(
                "The Early line names no whole decision id. Write it as:\n{}",
                swarm_domain::CHECK_EARLY_PASS_FORM
            )));
        }
        (CheckResult::Pass, None) => {
            return Err(TaskStoreError::InvalidCheck(format!(
                "This check is not due for another {}: a fix is judged a pass once it has run as \
                 long as the check says, and it comes back to you then. A fail can be handed in \
                 now (ADR 0235). If its bar is a count read at one moment, add \"After: at once \
                 from the {environment} deployment\" (ADR 0233). To pass it now, ask the operator \
                 on a card on this Check whether it has read enough, and cite their answer \
                 (ADR 0235):\n{}",
                duration_words(((left + 3599) / 3600).max(1) * 3600),
                swarm_domain::CHECK_EARLY_PASS_FORM
            )));
        }
    };
    Ok(CheckHandoff {
        result: Some(result),
        early: Some(early),
        ..CheckHandoff::default()
    })
}

/// Confirms the card an early pass cites is the operator's resolved answer on
/// this Check, and fills in what they chose for its note (ADR 0235). The same
/// test a date hold's decision source meets (ADR 0223): resolved, on this
/// task, not superseded, and not a command card Queen granted.
pub(crate) fn confirm_early_pass(
    transaction: &Transaction<'_>,
    check: TaskId,
    handoff: &mut CheckHandoff,
) -> Result<(), TaskStoreError> {
    let Some(EarlyHandIn::Operator { decision, answer }) = &mut handoff.early else {
        return Ok(());
    };
    let found: Option<(Option<String>, Option<String>)> = transaction
        .query_row(
            "SELECT d.resolution_action, d.resolution_answers FROM decision_requests d
             JOIN task_decision_membership m ON m.decision_id = d.id AND m.task_id = ?2
             WHERE d.id = ?1 AND d.state = 'resolved'
               AND d.granted_by_queen IS NULL AND d.superseded_by IS NULL",
            params![decision.as_str(), check.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((action, answers)) = found else {
        return Err(TaskStoreError::InvalidCheck(format!(
            "Decision {decision} is not the operator's resolved answer on a card on this Check. \
             Ask them on a card on this Check whether it has read enough to pass now, and cite \
             their answer once they give it (ADR 0235):\n{}",
            swarm_domain::CHECK_EARLY_PASS_FORM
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
    *answer = clip(&chosen, 300);
    Ok(())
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

fn duration_words(seconds: i64) -> String {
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

/// Files the Check task a handoff's Check line asks for (ADR 0222), assigned
/// to the worker who finished `checked`. Returns none when an open Check task
/// already reads the same thing, as after a handoff is sent back and made
/// again.
pub(crate) fn file(
    transaction: &Transaction<'_>,
    checked: TaskId,
    request: &CheckRequest,
) -> Result<Option<TaskId>, TaskStoreError> {
    let already: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_checks
             WHERE checks_task_id = ?1 AND what = ?2 AND result IS NULL)",
        params![checked.to_string(), request.what],
        |row| row.get(0),
    )?;
    if already {
        return Ok(None);
    }
    let origin = origin(transaction, checked)?;
    let environment = request.environment.as_str();
    let at_once = request.after_seconds == CHECK_AT_ONCE_SECONDS;
    let id = insert_draft(
        transaction,
        origin.hive_id,
        // Named for the work it checks, which is what the board needs to
        // tell; what it reads is in its description.
        &clip(&format!("Check: {}", origin.title), MAX_TASK_TITLE_BYTES),
        &describe(&origin.title, checked, request),
        TaskPriority::Normal,
        &origin.workspace,
        &TaskActivityActor::system(),
    )?;
    record_state(
        transaction,
        id,
        "draft",
        "ready",
        &format!(
            "Filed from the handoff of task {checked}, which carried a Check line (ADR 0222)."
        ),
    )?;
    record_state(
        transaction,
        id,
        "ready",
        "blocked",
        &if at_once {
            format!(
                "Waits for the {environment} deployment of task {checked}, and is due then: its \
                 bar is a count (ADR 0233)."
            )
        } else {
            format!(
                "Waits for the {environment} deployment of task {checked}, then {}.",
                duration_words(request.after_seconds)
            )
        },
    )?;
    transaction.execute(
        "INSERT INTO task_checks
             (task_id, checks_task_id, what, after_seconds, environment, pass_when, filed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, unixepoch())",
        params![
            id.to_string(),
            checked.to_string(),
            request.what,
            request.after_seconds,
            environment,
            request.pass_when,
        ],
    )?;
    if let Some(worker) = origin.worker {
        // Where others share the repository, the one who did the work keeps it
        // only for a reason (ADR 0282).
        if let Some(why) = &request.stays_because {
            crate::shared_tasks::pin_within(
                transaction,
                id,
                worker,
                &TaskActivityActor::system(),
                why,
            )?;
        } else {
            assign_task_within(
                transaction,
                id,
                worker,
                &TaskActivityActor::system(),
                "The worker that finished the work it checks.",
            )?;
        }
    }
    let when = if at_once {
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
            "Filed Check task {id}: {what}, {when}. Passes when: {pass_when}",
            what = request.what,
            pass_when = request.pass_when,
        ),
    )?;
    start_if_already_deployed(transaction, id, checked, request)?;
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(Some(id))
}

/// What a Check task's description tells its worker.
fn describe(title: &str, checked: TaskId, request: &CheckRequest) -> String {
    let environment = request.environment.as_str();
    let (after, comes_back) = if request.after_seconds == CHECK_AT_ONCE_SECONDS {
        (
            "at once".to_owned(),
            format!(
                "as soon as that task's {environment} deployment is recorded, or as that task \
                 closes without one"
            ),
        )
    } else {
        let after = duration_words(request.after_seconds);
        let comes_back = format!(
            "{after} after that task's {environment} deployment went live, as recorded on it, or \
             after that task closes without one"
        );
        (after, comes_back)
    };
    format!(
        "Check what \"{title}\" (task {checked}) shipped, once it has run.\n\n\
         Check: {what}\n\
         After: {after} from the {environment} deployment\n\
         Pass when: {pass_when}\n\n\
         It comes back {comes_back}. Read what it names, then move this task to Review \
         with:\n\n\
         Read: <what you read, with its numbers>\n\
         Pass when: {pass_when}\n\
         Result: pass or fail\n\n\
         A pass closes it. A fail closes it too, and files a follow-up linked to that task.",
        what = request.what,
        pass_when = request.pass_when,
    )
}

/// Starts a just-filed check's clock at the earliest deployment already
/// recorded on `checked` that it names, when the handoff came after it: the
/// change has been live there since then (ADR 0232).
fn start_if_already_deployed(
    transaction: &Transaction<'_>,
    check: TaskId,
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
        start(
            transaction,
            check,
            request.after_seconds,
            &request.what,
            deployed_at,
        )?;
    }
    Ok(())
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
    let waiting: Vec<(String, String, i64, String)> = {
        let mut statement = transaction.prepare(
            "SELECT task_id, environment, after_seconds, what FROM task_checks
             WHERE checks_task_id = ?1 AND result IS NULL
               AND (started_at IS NULL OR started_at > ?2)",
        )?;
        statement
            .query_map(params![checked.to_string(), deployed_at], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<_, _>>()?
    };
    for (check, named, after_seconds, what) in waiting {
        let named = CheckEnvironment::parse(&named)
            .ok_or_else(|| TaskStoreError::IntegrityFailure("check environment".into()))?;
        if named.started_by(environment, completes_task) {
            let check = check
                .parse()
                .map_err(|_| TaskStoreError::IntegrityFailure("check task id".into()))?;
            start(transaction, check, after_seconds, &what, deployed_at)?;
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
/// still waiting closes with it.
///
/// ⚠️ NOT A REFUSAL AT THE HANDOFF, which cannot tell. In all 26 cases measured
/// the worker reported that its task had no commits after handing it off.
pub(crate) fn settle_closed(
    transaction: &Transaction<'_>,
    checked: TaskId,
    closed_as: swarm_domain::TaskState,
    at: i64,
) -> Result<(), TaskStoreError> {
    use swarm_domain::TaskState;
    let unstarted: Vec<(String, String, i64, String, String)> = transaction
        .prepare(
            "SELECT c.task_id, c.environment, c.after_seconds, c.what, t.state
             FROM task_checks c JOIN tasks t ON t.id = c.task_id
             WHERE c.checks_task_id = ?1 AND c.result IS NULL AND c.started_at IS NULL
               AND t.removed_at IS NULL AND t.state NOT IN ('completed', 'abandoned')",
        )?
        .query_map([checked.to_string()], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    for (check, environment, after_seconds, what, state) in unstarted {
        let check: TaskId = check
            .parse()
            .map_err(|_| TaskStoreError::IntegrityFailure("check task id".into()))?;
        if closed_as == TaskState::Abandoned {
            if state == TaskState::Blocked.to_string() {
                record_state(
                    transaction,
                    check,
                    &state,
                    "abandoned",
                    &format!(
                        "Task {checked} was abandoned before any {environment} deployment, so \
                         there is nothing to check (ADR 0261)."
                    ),
                )?;
            }
            continue;
        }
        start(transaction, check, after_seconds, &what, at)?;
        note_on(
            transaction,
            check,
            &format!(
                "Task {checked} closed with no {environment} deployment recorded on it, so this \
                 check counts from {} (ADR 0261). If the change went live earlier, record that \
                 deployment on the task with its deployed_at, and the clock moves back to it.",
                utc_minute(at),
            ),
        )?;
    }
    Ok(())
}

/// Starts one check's clock: due After from the deployment, on a date wait
/// that the return-at-a-date path hands back.
///
/// A clock already running moves EARLIER when the change went live before it
/// started, and never later (ADR 0232). Recording a deployment is not the
/// deployment: on 2026-12-08 five were recorded 14 to 40 hours after their
/// changes went live, every clock started at the recording, and a window that
/// had already closed kept its Check Scheduled for another day.
fn start(
    transaction: &Transaction<'_>,
    check: TaskId,
    after_seconds: i64,
    what: &str,
    deployed_at: i64,
) -> Result<(), TaskStoreError> {
    let due = deployed_at.saturating_add(after_seconds);
    let running_due: Option<i64> = transaction
        .query_row(
            "SELECT due_at FROM task_checks WHERE task_id = ?1",
            [check.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let started = transaction.execute(
        "UPDATE task_checks SET started_at = ?2, due_at = ?3
         WHERE task_id = ?1 AND result IS NULL AND (started_at IS NULL OR started_at > ?2)",
        params![check.to_string(), deployed_at, due],
    )?;
    if started == 0 {
        return Ok(());
    }
    let needs: String = format!("The check is due: {what}")
        .chars()
        .take(MAX_WAIT_NEEDS_CHARS)
        .collect();
    // Only a Check task still waiting gets the date. One its worker moved on
    // keeps what it has.
    let changed = transaction.execute(
        &format!(
            "INSERT INTO task_waits
                 (task_id, block_sequence, kind, needs, resume_at, created_at, actor_kind)
             SELECT t.id, {entry}, 'date', ?2, ?3, unixepoch(), 'system'
             FROM tasks t WHERE t.id = ?1 AND t.state = 'blocked'
             ON CONFLICT(task_id, block_sequence) DO NOTHING",
            entry = wait_block_entry!(),
        ),
        params![check.to_string(), needs, due],
    )?;
    if changed > 0 {
        transaction.execute(
            "UPDATE tasks SET blocked_until = ?2, updated_at = unixepoch() WHERE id = ?1",
            params![check.to_string(), due],
        )?;
    } else if let Some(running_due) = running_due {
        move_clock_back(transaction, check, running_due, due)?;
    }
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(())
}

/// Moves the date a running check waits on back to its earlier due time, and
/// says so on the Check task. Only the wait the clock itself set moves: one
/// its worker set is theirs and keeps its date.
fn move_clock_back(
    transaction: &Transaction<'_>,
    check: TaskId,
    running_due: i64,
    due: i64,
) -> Result<(), TaskStoreError> {
    let moved = transaction.execute(
        &format!(
            "UPDATE task_waits SET resume_at = ?2
             WHERE task_id = ?1 AND kind = 'date' AND actor_kind = 'system'
               AND resume_at = ?3 AND done_at IS NULL
               AND block_sequence =
                   (SELECT {entry} FROM tasks t WHERE t.id = ?1 AND t.state = 'blocked')",
            entry = wait_block_entry!(),
        ),
        params![check.to_string(), due, running_due],
    )?;
    if moved > 0 {
        transaction.execute(
            "UPDATE tasks SET blocked_until = ?2, updated_at = unixepoch()
             WHERE id = ?1 AND blocked_until = ?3",
            params![check.to_string(), due, running_due],
        )?;
    }
    note_on(
        transaction,
        check,
        &format!(
            "This check is now due {} rather than {}: a deployment recorded on the checked \
             task went live before its clock started (ADR 0232).",
            utc_minute(due),
            utc_minute(running_due),
        ),
    )
}

fn utc_minute(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or_else(
        || at.to_string(),
        |at| at.format("%Y-%m-%d %H:%MZ").to_string(),
    )
}

/// Records how a Check task came out, from its own handoff (ADR 0222), and
/// an empty commit report, so the sweep that settles work which built
/// nothing completes it. A fail files a follow-up for the same worker, once.
pub(crate) fn record_result(
    transaction: &Transaction<'_>,
    check: TaskId,
    result: CheckResult,
    handoff: &str,
    early: Option<&EarlyHandIn>,
) -> Result<(), TaskStoreError> {
    type Row = (String, String, String, Option<String>, String, Option<i64>);
    let (checked, what, pass_when, follow_up, environment, due): Row = transaction.query_row(
        "SELECT checks_task_id, what, pass_when, follow_up_task_id, environment, due_at
         FROM task_checks WHERE task_id = ?1",
        [check.to_string()],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        },
    )?;
    let checked: TaskId = checked
        .parse()
        .map_err(|_| TaskStoreError::IntegrityFailure("checked task id".into()))?;
    let before = due.map_or_else(|| "its time".to_owned(), utc_minute);
    match early {
        Some(EarlyHandIn::Count) => {
            // Restated at once (ADR 0233): due at its deployment, as if filed so.
            transaction.execute(
                "UPDATE task_checks SET after_seconds = ?2, due_at = started_at
                 WHERE task_id = ?1 AND started_at IS NOT NULL",
                params![check.to_string(), CHECK_AT_ONCE_SECONDS],
            )?;
            note_on(
                transaction,
                check,
                &format!(
                    "Handed in before {before}: its worker restated its After as at once from \
                     the {environment} deployment, because its bar is a count read at one \
                     moment (ADR 0233)."
                ),
            )?;
        }
        // The window stays as filed: the note says why it closed inside it.
        Some(EarlyHandIn::Failed) => note_on(
            transaction,
            check,
            &format!(
                "Handed in as a fail before {before}: a bar that has broken cannot pass, so it \
                 closed without waiting out its window (ADR 0235)."
            ),
        )?,
        Some(EarlyHandIn::Operator { decision, answer }) => note_on(
            transaction,
            check,
            &format!(
                "Handed in as a pass before {before}, on the operator's answer to decision \
                 {decision}: \"{answer}\" (ADR 0235)."
            ),
        )?,
        None => {}
    }
    transaction.execute(
        "UPDATE task_checks SET result = ?2 WHERE task_id = ?1",
        params![check.to_string(), result.as_str()],
    )?;
    transaction.execute(
        "INSERT INTO task_commit_reports (task_id, workspace, repository_state, reported_at)
         SELECT id, workspace, 'read', unixepoch() FROM tasks WHERE id = ?1
         ON CONFLICT(task_id) DO NOTHING",
        [check.to_string()],
    )?;
    match result {
        CheckResult::Pass => note_on(
            transaction,
            checked,
            &format!("Check task {check} passed: {what}. Its bar: {pass_when}"),
        )?,
        CheckResult::Fail if follow_up.is_none() => {
            let follow_up =
                file_follow_up(transaction, check, checked, &what, &pass_when, handoff)?;
            note_on(
                transaction,
                checked,
                &format!(
                    "Check task {check} failed: {what}. Its bar: {pass_when}. Filed follow-up {follow_up}."
                ),
            )?;
        }
        CheckResult::Fail => {}
    }
    insert_control_room_event(transaction, ControlRoomEventKind::TasksChanged)?;
    Ok(())
}

fn file_follow_up(
    transaction: &Transaction<'_>,
    check: TaskId,
    checked: TaskId,
    what: &str,
    pass_when: &str,
    handoff: &str,
) -> Result<TaskId, TaskStoreError> {
    let origin = origin(transaction, check)?;
    let checked_title: String = transaction.query_row(
        "SELECT title FROM tasks WHERE id = ?1",
        [checked.to_string()],
        |row| row.get(0),
    )?;
    let description = format!(
        "The check on \"{checked_title}\" (task {checked}) failed, so that work did not do \
         what it was for. Find out why and fix it.\n\n\
         Check: {what}\n\
         Pass when: {pass_when}\n\n\
         What Check task {check} read:\n{handoff}"
    );
    let id = insert_draft(
        transaction,
        origin.hive_id,
        &clip(
            &format!("Follow-up: {checked_title} failed its check"),
            MAX_TASK_TITLE_BYTES,
        ),
        &clip(&description, crate::MAX_TASK_DESCRIPTION_BYTES),
        origin.priority,
        &origin.workspace,
        &TaskActivityActor::system(),
    )?;
    record_state(
        transaction,
        id,
        "draft",
        "ready",
        &format!("Filed because Check task {check} failed (ADR 0222)."),
    )?;
    if let Some(worker) = origin.worker {
        assign_task_within(
            transaction,
            id,
            worker,
            &TaskActivityActor::system(),
            "The worker whose check failed.",
        )?;
    }
    transaction.execute(
        "UPDATE task_checks SET follow_up_task_id = ?2 WHERE task_id = ?1",
        params![check.to_string(), id.to_string()],
    )?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        BlockedLane, DecisionRequestKind, DecisionUrgency, NextMoveOwner, ProviderKind, TaskId,
        TaskState, WorkerId, WorkerSessionId,
    };

    use crate::{NewDecisionRequest, TaskStore, TaskStoreError};

    const BAR: &str = "fewer than 5 refusals an hour across the day";

    fn handoff(environment: &str) -> String {
        format!(
            "Merged and reloaded.\n\
             Check: the refusal count in the API log\n\
             After: 24 hours from the {environment} deployment\n\
             Pass when: {BAR}"
        )
    }

    fn pass_note() -> String {
        format!("Read: 3 refusals an hour at most, 41 in 24 hours\nPass when: {BAR}\nResult: pass")
    }

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn count_bar(environment: &str) -> String {
        format!(
            "Wrote the corrected strings.\n\
             Check: the 22 live strings\n\
             After: at once from the {environment} deployment\n\
             Pass when: 22 of 22 match"
        )
    }

    /// ADR 0261, in the order it happens: a write to production data is handed
    /// off with its Check, reported as no commits, and settled by the sweep.
    /// The Check is due, and its worker hands it in.
    #[test]
    fn a_check_on_work_that_built_nothing_is_due_once_the_sweep_closes_it() {
        let (store, _worker, task) = working("Correct 22 strings");
        store
            .transition_task_with_note(task, TaskState::Review, &count_bar("production"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        store
            .record_task_commits(
                task,
                "/workspace",
                swarm_domain::CommitRepositoryState::Read,
                &[],
                now(&store),
            )
            .unwrap();
        assert_eq!(store.get_task(check).unwrap().check.unwrap().due_at, None);

        let before = now(&store);
        let swept = store
            .settle_reviewed_work_without_deployment_page(before, None)
            .unwrap();
        assert_eq!(swept.closed, [task]);
        let due = store.get_task(check).unwrap().check.unwrap().due_at;
        assert!(
            due.is_some_and(|due| (before..=now(&store)).contains(&due)),
            "due as its task closes: {due:?}"
        );
        assert!(handed_in_saying(
            &store,
            check,
            &["closed with no production deployment recorded"]
        ));
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap().resumed,
            [check],
            "handed back to its worker, with nobody recording anything"
        );
        store.transition_task(check, TaskState::Active).unwrap();
        store
            .transition_task_with_note(
                check,
                TaskState::Review,
                "Read: 22 of 22 match\nPass when: 22 of 22 match\nResult: pass",
            )
            .unwrap();
        assert_eq!(
            store.get_task(check).unwrap().check.unwrap().result,
            Some(swarm_domain::CheckResult::Pass)
        );
    }

    /// ADR 0282: any worker of the repository may be given a Check, so whoever
    /// holds it reads the task it checks, and whoever holds a failed one's
    /// follow-up reads both. Holding neither opens nothing.
    #[test]
    fn whoever_holds_a_check_or_its_follow_up_reads_what_it_is_about() {
        let (store, _worker, checked, check) = started_check(2 * 24 * 3600);
        let sibling = store
            .create_worker(
                "Sibling",
                ProviderKind::ClaudeCode,
                "/workspace-2",
                false,
                2,
            )
            .unwrap();
        let reads = |task: TaskId| store.worker_reads_linked_task(sibling.id, task).unwrap();
        assert!(!reads(checked) && !reads(check));

        store.resume_cleared_waits(now(&store)).unwrap();
        store.assign_task_to_worker(check, sibling.id).unwrap();
        assert!(reads(checked), "the Check's holder reads what it checks");

        store
            .bind_worker_session(sibling.id, WorkerSessionId::new())
            .unwrap();
        store.transition_task(check, TaskState::Active).unwrap();
        let bar = store.get_task(check).unwrap().check.unwrap().pass_when;
        store
            .transition_task_with_note(
                check,
                TaskState::Review,
                &format!("Read: 900 refusals an hour\nPass when: {bar}\nResult: fail"),
            )
            .unwrap();
        let follow_up = store
            .get_task(check)
            .unwrap()
            .check
            .unwrap()
            .follow_up_task_id
            .unwrap();
        let third = store
            .create_worker("Third", ProviderKind::ClaudeCode, "/workspace-3", false, 3)
            .unwrap();
        store.assign_task_to_worker(follow_up, third.id).unwrap();
        for task in [checked, check] {
            assert!(store.worker_reads_linked_task(third.id, task).unwrap());
        }
    }

    /// The write's own go-live still counts when somebody records it after the
    /// task closed (ADR 0232).
    #[test]
    fn a_deployment_recorded_after_the_closing_moves_its_check_back() {
        let (store, _worker, task) = working("Correct 22 strings");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        store
            .transition_task_with_note(task, TaskState::Completed, "Read the rows back.")
            .unwrap();
        let due = store
            .get_task(check)
            .unwrap()
            .check
            .unwrap()
            .due_at
            .unwrap();
        let live = now(&store) - 3 * 3600;
        store
            .record_task_deployment(task, "production", "data write", live)
            .unwrap();
        let moved = store
            .get_task(check)
            .unwrap()
            .check
            .unwrap()
            .due_at
            .unwrap();
        assert_eq!(moved, live + 24 * 3600);
        assert!(moved < due);
    }

    /// A release closes its task with the production checks already started,
    /// and one on development that nobody recorded counts from the release.
    #[test]
    fn a_release_starts_the_check_its_environment_never_reached() {
        let (store, _worker, task) = working("Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("development"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        let live = now(&store) - 600;
        store
            .record_task_deployment(task, "production", "v1.2.3", live)
            .unwrap();
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Completed);
        assert_eq!(
            store.get_task(check).unwrap().check.unwrap().due_at,
            Some(live + 24 * 3600)
        );
    }

    /// Abandoned work shipped nothing: a check still waiting for it closes with
    /// it, and one already counting a real deployment runs on.
    #[test]
    fn abandoned_work_takes_only_its_unstarted_checks_with_it() {
        let (store, _worker, task) = working("Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        store.transition_task(task, TaskState::Abandoned).unwrap();
        assert_eq!(store.get_task(check).unwrap().state, TaskState::Abandoned);
        assert!(handed_in_saying(&store, check, &["nothing to check"]));

        let (store, _worker, task, running) = started_check(3600);
        store.transition_task(task, TaskState::Abandoned).unwrap();
        assert_eq!(store.get_task(running).unwrap().state, TaskState::Blocked);
    }

    /// A Check never completes from Blocked, even on evidence (ADR 0311): its
    /// handoff is what records how it came out.
    #[test]
    fn a_check_never_completes_from_blocked() {
        let (store, _worker, _task, check) = started_check(2 * 86_400);
        store
            .record_task_commits(
                check,
                "/workspace",
                swarm_domain::CommitRepositoryState::Read,
                &[],
                1,
            )
            .unwrap();
        store
            .claim_completion_exemption(check, "Nothing to deploy.", None, 1)
            .unwrap();
        store
            .approve_completion_exemption(check, "operator", "Read it.", 2)
            .unwrap();
        let refused = store
            .transition_task_with_note_as(
                check,
                TaskState::Completed,
                &pass_note(),
                &swarm_domain::TaskActivityActor::operator(),
            )
            .unwrap_err();
        assert!(
            matches!(&refused, TaskStoreError::InvalidCheck(why) if why.contains("its handoff")),
            "{refused}"
        );
        assert_eq!(store.get_task(check).unwrap().state, TaskState::Blocked);
    }

    /// A store with a running worker holding one Active task.
    fn working(title: &str) -> (TaskStore, WorkerId, TaskId) {
        working_in(TaskStore::in_memory().unwrap(), title)
    }

    fn working_in(store: TaskStore, title: &str) -> (TaskStore, WorkerId, TaskId) {
        let worker = store
            .create_worker("Builder", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        let task = store.create_task(title, "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker.id).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        (store, worker.id, task.id)
    }

    fn checks_on(store: &TaskStore, checked: TaskId) -> Vec<TaskId> {
        let connection = store.connection().unwrap();
        let mut statement = connection
            .prepare("SELECT task_id FROM task_checks WHERE checks_task_id = ?1 ORDER BY filed_at")
            .unwrap();
        statement
            .query_map([checked.to_string()], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|id| id.unwrap().parse().unwrap())
            .collect()
    }

    fn queued_briefings(store: &TaskStore, task: TaskId) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM task_dispatches WHERE task_id = ?1 AND state = 'queued'",
                [task.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// Files a check on a finished task and starts its clock `ago` seconds
    /// before now, so it is due when `ago` is a day or more.
    fn started_check(ago: i64) -> (TaskStore, WorkerId, TaskId, TaskId) {
        let (store, worker, task) = working("Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        let at = now(&store) - ago;
        store
            .record_task_deployment(task, "production", "v1.2.3", at)
            .unwrap();
        (store, worker, task, check)
    }

    #[test]
    fn a_check_line_files_a_check_task_that_waits_for_its_deployment() {
        let (store, worker, task) = working("Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        let [check] = checks_on(&store, task)[..] else {
            panic!("one Check task");
        };
        let filed = store.get_task(check).unwrap();
        assert_eq!(filed.title, "Check: Stop the refusal storm");
        assert_eq!(filed.state, TaskState::Blocked);
        assert_eq!(
            filed.assigned_worker_id,
            Some(worker),
            "the worker who did the work"
        );
        // Blocked by the task it checks until that is deployed (ADR 0240).
        assert_eq!(filed.lane, Some(BlockedLane::Blocked));
        let through = filed.lane_through.as_ref().expect("names its original");
        assert_eq!(
            (through.task_id, through.title.as_str()),
            (task, "Stop the refusal storm")
        );
        assert_eq!(
            filed.next_move_owner,
            NextMoveOwner::Blocked,
            "nobody owes a move before the deployment, Queen least of all"
        );
        assert!(filed.description.contains(BAR));
        let carried = filed.check.unwrap();
        assert_eq!(carried.checks_task_id, task);
        assert_eq!(carried.checks_task_title, "Stop the refusal storm");
        assert_eq!((carried.due_at, carried.result), (None, None));
        assert_eq!(queued_briefings(&store, check), 0, "nothing to start yet");

        // Handed back and handed off again with the same line: still one.
        store.transition_task(task, TaskState::Active).unwrap();
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        assert_eq!(checks_on(&store, task), vec![check]);

        // Staging and this Hive's development build do not start a
        // production clock.
        let at = now(&store);
        store
            .record_partial_task_deployment(task, "staging slot", "abc", at)
            .unwrap();
        store
            .record_partial_task_deployment(
                task,
                "this Hive, reloaded from its checkout",
                "abc",
                at,
            )
            .unwrap();
        assert_eq!(store.get_task(check).unwrap().check.unwrap().due_at, None);

        store
            .record_task_deployment(task, "production", "v1.2.3", at)
            .unwrap();
        let started = store.get_task(check).unwrap();
        let due = at + 24 * 3600;
        assert_eq!(started.check.as_ref().unwrap().started_at, Some(at));
        assert_eq!(started.check.as_ref().unwrap().due_at, Some(due));
        assert_eq!(started.blocked_until, Some(due));
        assert_eq!(started.lane, Some(BlockedLane::Scheduled));

        assert!(
            store
                .resume_cleared_waits(due - 1)
                .unwrap()
                .resumed
                .is_empty()
        );
        assert_eq!(
            store.resume_cleared_waits(due).unwrap().resumed,
            vec![check]
        );
        assert_eq!(store.get_task(check).unwrap().state, TaskState::Ready);
        assert_eq!(queued_briefings(&store, check), 1, "its worker is told");
    }

    #[test]
    fn a_wrongly_written_check_line_refuses_the_whole_handoff() {
        let (store, _, task) = working("Stop the refusal storm");
        let refused = store
            .transition_task_with_note(
                task,
                TaskState::Review,
                "Check: the refusal count\nPass when: fewer than 5 an hour",
            )
            .unwrap_err();
        let TaskStoreError::InvalidCheck(said) = refused else {
            panic!("refused as a Check line: {refused:?}");
        };
        assert!(said.contains("After:"), "{said}");
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        assert!(checks_on(&store, task).is_empty());
    }

    #[test]
    fn a_deployment_recorded_before_the_handoff_starts_the_clock_at_filing() {
        let (store, _, task) = working("Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, "Merged.")
            .unwrap();
        let at = now(&store) - 3600;
        store
            .record_partial_task_deployment(task, "production", "v1.2.3", at)
            .unwrap();
        // A later staging record does not hide the production one.
        store
            .record_partial_task_deployment(task, "staging slot", "v1.2.4", at + 60)
            .unwrap();
        // Nor does a later production one: the change has been live there
        // since the first (ADR 0232).
        store
            .record_partial_task_deployment(task, "production", "v1.2.5", at + 120)
            .unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        let check = store.get_task(checks_on(&store, task)[0]).unwrap();
        assert_eq!(check.check.unwrap().due_at, Some(at + 24 * 3600));
        assert_eq!(check.blocked_until, Some(at + 24 * 3600));
    }

    #[test]
    fn a_running_clock_moves_back_to_when_the_change_went_live_and_never_forward() {
        // Recorded when somebody got to it, a day after the change went live.
        let (store, _, task, check) = started_check(0);
        let recorded = store.get_task(check).unwrap().check.unwrap().started_at;
        let went_live = recorded.unwrap() - 25 * 3600;
        store
            .record_task_deployment(task, "production", "v1.2.3, live a day earlier", went_live)
            .unwrap();
        let moved = store.get_task(check).unwrap();
        let due = went_live + 24 * 3600;
        assert_eq!(moved.check.as_ref().unwrap().started_at, Some(went_live));
        assert_eq!(moved.check.as_ref().unwrap().due_at, Some(due));
        assert_eq!(moved.blocked_until, Some(due), "its date moved with it");
        let history = store.list_task_activity(check, 50).unwrap();
        assert!(
            history
                .events
                .iter()
                .any(|line| line.note.contains("is now due")),
            "the Check task says why its date moved"
        );
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap().resumed,
            vec![check],
            "a window that already closed is due now"
        );

        // A later go-live never pushes it back out.
        store
            .record_task_deployment(task, "production", "v1.2.4", went_live + 3600)
            .unwrap();
        assert_eq!(
            store.get_task(check).unwrap().check.unwrap().due_at,
            Some(due)
        );

        // Nothing moves a check that has been handed in.
        store.transition_task(check, TaskState::Active).unwrap();
        store
            .transition_task_with_note(check, TaskState::Review, &pass_note())
            .unwrap();
        store
            .record_task_deployment(task, "production", "v1.2.2", went_live - 3600)
            .unwrap();
        let handed_in = store.get_task(check).unwrap().check.unwrap();
        assert_eq!(
            (handed_in.started_at, handed_in.due_at),
            (Some(went_live), Some(due))
        );
    }

    #[test]
    fn a_clock_moved_back_leaves_a_wait_its_worker_set() {
        let (store, _, task, check) = started_check(0);
        store.transition_task(check, TaskState::Active).unwrap();
        store
            .transition_task_with_note(
                check,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: turn the export back on so the count can be read",
            )
            .unwrap();
        let before = store.get_task(check).unwrap().blocked_until;
        let went_live = now(&store) - 25 * 3600;
        store
            .record_task_deployment(task, "production", "v1.2.3, live a day earlier", went_live)
            .unwrap();
        let theirs = store.get_task(check).unwrap();
        assert_eq!(
            theirs.check.as_ref().unwrap().due_at,
            Some(went_live + 24 * 3600),
            "the clock moved"
        );
        assert_eq!(theirs.state, TaskState::Blocked);
        assert_eq!(
            theirs.blocked_until, before,
            "the worker's wait kept its date"
        );
        assert!(
            store
                .resume_cleared_waits(now(&store))
                .unwrap()
                .resumed
                .is_empty(),
            "it still waits on the operator"
        );
    }

    /// Ordinary normal work, Ready since `days` ago.
    fn older_work(store: &TaskStore, days: i64) -> TaskId {
        let task = store
            .create_task("Tidy the logs", "/projects/petal-1")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        let since = now(store) - days * 24 * 3600;
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET occurred_at = ?2 WHERE task_id = ?1 AND to_state = 'ready'",
                rusqlite::params![task.id.to_string(), since],
            )
            .unwrap();
        task.id
    }

    /// Each Ready task's place and reason, as the board shows them.
    fn ready_order(store: &TaskStore) -> Vec<(TaskId, String)> {
        crate::ready_order::rank_now(store, now(store));
        store
            .list_tasks()
            .unwrap()
            .into_iter()
            .filter(|task| task.state == TaskState::Ready)
            .map(|task| (task.id, task.ready_order.unwrap().reason))
            .collect()
    }

    /// ADR 0291: a Check whose time has come is due that day. It is handed out
    /// ahead of ordinary work that has waited longer, and says it is a Check.
    /// Moved to Ready before then, it is ordinary work.
    #[test]
    fn a_due_check_is_handed_out_ahead_of_older_ordinary_work() {
        let (store, _, _, check) = started_check(25 * 3600);
        store.resume_cleared_waits(now(&store)).unwrap();
        let older = older_work(&store, 1);
        let ranked = ready_order(&store);
        assert_eq!(
            ranked.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [check, older]
        );
        // Due an hour ago: today, or yesterday just after midnight.
        let reason = &ranked[0].1;
        assert!(
            reason == "a Check due today" || reason.starts_with("a Check due since "),
            "{reason}"
        );
        assert_eq!(ranked[1].1, "normal priority");

        let (store, _, _, check) = started_check(3600);
        store.transition_task(check, TaskState::Ready).unwrap();
        let older = older_work(&store, 1);
        let ranked = ready_order(&store);
        assert_eq!(
            ranked,
            [
                (older, "normal priority".to_owned()),
                (check, "normal priority".to_owned())
            ],
            "a Check not yet due waits like any work"
        );
    }

    #[test]
    fn a_check_task_hands_in_its_result_only_when_due_and_against_its_bar() {
        let (store, _, _, check) = started_check(3600);
        store.transition_task(check, TaskState::Active).unwrap();
        let early = store
            .transition_task_with_note(check, TaskState::Review, &pass_note())
            .unwrap_err();
        assert!(
            matches!(&early, TaskStoreError::InvalidCheck(said) if said.contains("not due for another 23 hours")),
            "{early:?}"
        );
        let parked = store
            .transition_task_with_note(check, TaskState::AwaitingRelease, &pass_note())
            .unwrap_err();
        assert!(
            matches!(parked, TaskStoreError::InvalidCheck(_)),
            "{parked:?}"
        );

        let (store, _, task, check) = started_check(25 * 3600);
        store.resume_cleared_waits(now(&store)).unwrap();
        store.transition_task(check, TaskState::Active).unwrap();
        let reworded = store
            .transition_task_with_note(
                check,
                TaskState::Review,
                "Read: 9 an hour\nPass when: fewer than 10 refusals an hour\nResult: pass",
            )
            .unwrap_err();
        assert!(
            matches!(&reworded, TaskStoreError::InvalidCheck(said) if said.contains(BAR)),
            "the refusal gives the bar it was filed with: {reworded:?}"
        );
        store
            .transition_task_with_note(check, TaskState::Review, &pass_note())
            .unwrap();
        let closed = store.get_task(check).unwrap();
        assert_eq!(
            closed.check.unwrap().result,
            Some(swarm_domain::CheckResult::Pass)
        );
        let settled = store
            .settle_reviewed_work_without_deployment_page(now(&store), None)
            .unwrap();
        assert!(settled.closed.contains(&check), "a check builds nothing");
        assert_eq!(store.get_task(check).unwrap().state, TaskState::Completed);
        let history = store.list_task_activity(task, 100).unwrap();
        assert!(
            history
                .events
                .iter()
                .any(|line| line.note.starts_with(&format!("Check task {check} passed"))),
            "the checked task says how its check came out"
        );
    }

    /// A handoff whose Check line has a count for its bar.
    fn count_handoff(after: &str) -> String {
        format!(
            "Merged and reloaded.\n\
             Check: blocked tasks whose answered wait still reads as Queen's\n\
             After: {after}\n\
             Pass when: 0 such tasks"
        )
    }

    #[test]
    fn a_count_bar_files_a_check_due_at_its_deployment() {
        let (store, _, task) = working("Answered waits stop raising review runs");
        // Written wrongly, "at once" refuses the whole handoff like any Check line.
        let refused = store
            .transition_task_with_note(task, TaskState::Review, &count_handoff("at once"))
            .unwrap_err();
        assert!(
            matches!(&refused, TaskStoreError::InvalidCheck(said) if said.contains("at once")),
            "{refused:?}"
        );
        assert_eq!(store.get_task(task).unwrap().state, TaskState::Active);
        assert!(checks_on(&store, task).is_empty());

        store
            .transition_task_with_note(
                task,
                TaskState::Review,
                &count_handoff("at once from the production deployment"),
            )
            .unwrap();
        let [check] = checks_on(&store, task)[..] else {
            panic!("one Check task");
        };
        let filed = store.get_task(check).unwrap();
        assert_eq!(
            filed.state,
            TaskState::Blocked,
            "its deployment is not recorded yet"
        );
        assert!(
            filed
                .description
                .contains("After: at once from the production deployment")
                && filed
                    .description
                    .contains("as soon as that task's production deployment is recorded"),
            "{}",
            filed.description
        );
        let carried = filed.check.unwrap();
        assert_eq!((carried.after_seconds, carried.due_at), (0, None));

        let at = now(&store);
        store
            .record_task_deployment(task, "production", "v1.2.3", at)
            .unwrap();
        let started = store.get_task(check).unwrap().check.unwrap();
        assert_eq!(started.due_at, Some(at));
        assert!(
            !started.holding,
            "due the moment its deployment is recorded"
        );
        assert_eq!(store.resume_cleared_waits(at).unwrap().resumed, vec![check]);
        assert_eq!(store.get_task(check).unwrap().state, TaskState::Ready);

        // Filed after its deployment was recorded, it is due from that record.
        let (store, _, task) = working("Answered waits stop raising review runs");
        store
            .transition_task_with_note(task, TaskState::Review, "Merged.")
            .unwrap();
        let at = now(&store) - 600;
        store
            .record_partial_task_deployment(
                task,
                "this Hive, reloaded from its checkout",
                "abc",
                at,
            )
            .unwrap();
        store.transition_task(task, TaskState::Active).unwrap();
        store
            .transition_task_with_note(
                task,
                TaskState::Review,
                &count_handoff("at once from the development deployment"),
            )
            .unwrap();
        let check = checks_on(&store, task)[0];
        assert_eq!(
            store.get_task(check).unwrap().check.unwrap().due_at,
            Some(at)
        );
        assert_eq!(
            store.resume_cleared_waits(now(&store)).unwrap().resumed,
            vec![check]
        );
    }

    #[test]
    fn a_check_whose_bar_is_a_count_is_handed_in_early_by_restating_its_after() {
        let (store, _, task) = working("Answered waits stop raising review runs");
        store
            .transition_task_with_note(
                task,
                TaskState::Review,
                &count_handoff("1 day from the production deployment"),
            )
            .unwrap();
        let check = checks_on(&store, task)[0];
        let at = now(&store) - 3600;
        store
            .record_task_deployment(task, "production", "v1.2.3", at)
            .unwrap();
        store.transition_task(check, TaskState::Active).unwrap();
        let hand_in = |after: &str| {
            format!("Read: 0 such tasks\nPass when: 0 such tasks\nResult: pass\nAfter: {after}")
        };

        let early = store
            .transition_task_with_note(
                check,
                TaskState::Review,
                "Read: 0 such tasks\nPass when: 0 such tasks\nResult: pass",
            )
            .unwrap_err();
        assert!(
            matches!(&early, TaskStoreError::InvalidCheck(said)
                if said.contains("not due for another 23 hours")
                    && said.contains("After: at once from the production deployment")),
            "the refusal says how a count is handed in: {early:?}"
        );
        // Another deployment, or a time, is not this check at once.
        for after in [
            "at once from the development deployment",
            "2 hours from the production deployment",
        ] {
            let refused = store
                .transition_task_with_note(check, TaskState::Review, &hand_in(after))
                .unwrap_err();
            assert!(
                matches!(refused, TaskStoreError::InvalidCheck(_)),
                "{after}: {refused:?}"
            );
        }
        // At once still quotes its bar as filed.
        let reworded = store
            .transition_task_with_note(
                check,
                TaskState::Review,
                "Read: 0\nPass when: none\nResult: pass\nAfter: at once from the production deployment",
            )
            .unwrap_err();
        assert!(
            matches!(&reworded, TaskStoreError::InvalidCheck(said) if said.contains("0 such tasks")),
            "{reworded:?}"
        );

        store
            .transition_task_with_note(
                check,
                TaskState::Review,
                &hand_in("at once from the production deployment"),
            )
            .unwrap();
        let closed = store.get_task(check).unwrap().check.unwrap();
        assert_eq!(closed.result, Some(swarm_domain::CheckResult::Pass));
        assert_eq!(
            (closed.after_seconds, closed.due_at),
            (0, Some(at)),
            "recorded as if filed at once"
        );
        let history = store.list_task_activity(check, 100).unwrap();
        assert!(
            history
                .events
                .iter()
                .any(|line| line.note.starts_with("Handed in before")
                    && line.note.contains("at once from the production deployment")),
            "the Check task says it was restated"
        );
    }

    #[test]
    fn the_at_once_step_keeps_every_check_and_widens_after() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("checks.sqlite");
        let (store, _, task) =
            working_in(TaskStore::open(&path).unwrap(), "Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        let at = now(&store) - 3600;
        store
            .record_task_deployment(task, "production", "v1.2.3", at)
            .unwrap();
        {
            // The table as schema 252 left it.
            let mut connection = store.connection().unwrap();
            let transaction = connection.transaction().unwrap();
            transaction
                .execute_batch("ALTER TABLE task_checks RENAME TO kept;")
                .unwrap();
            crate::task_checks::migrate_task_checks(&transaction, 252).unwrap();
            transaction
                .execute_batch("INSERT INTO task_checks SELECT * FROM kept; DROP TABLE kept;")
                .unwrap();
            assert!(
                transaction
                    .execute("UPDATE task_checks SET after_seconds = 0", [])
                    .is_err(),
                "schema 252 refuses at once"
            );
            transaction.commit().unwrap();
        }
        drop(store);

        let reopened = TaskStore::open(&path).unwrap();
        let kept = reopened.get_task(check).unwrap().check.unwrap();
        assert_eq!(
            (kept.after_seconds, kept.started_at, kept.due_at),
            (24 * 3600, Some(at), Some(at + 24 * 3600))
        );
        let connection = reopened.connection().unwrap();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, crate::CURRENT_SCHEMA_VERSION);
        connection
            .execute(
                "UPDATE task_checks SET after_seconds = 0, due_at = started_at",
                [],
            )
            .unwrap();
    }

    /// Raises a card on `task` asking the operator whether its check has read
    /// enough to pass now.
    fn card_on(store: &TaskStore, worker: WorkerId, task: TaskId) -> String {
        store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: Some(task),
                kind: DecisionRequestKind::Input,
                urgency: DecisionUrgency::Normal,
                title: "Pass this check now?",
                summary: "It has read 21 of its 24 hours with no refusal storm.",
                reason: "An early pass is the operator's call",
                risk: "",
                evidence: "",
                suggested_action: "Pass it now",
                allowed_actions: &["Pass it now".to_owned(), "Wait for its time".to_owned()],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap()
            .id
            .to_string()
    }

    /// Back to Active after a card moved it, as its worker would.
    fn active(store: &TaskStore, task: TaskId) {
        if store.get_task(task).unwrap().state != TaskState::Active {
            store.transition_task(task, TaskState::Active).unwrap();
        }
    }

    fn handed_in_saying(store: &TaskStore, check: TaskId, words: &[&str]) -> bool {
        store
            .list_task_activity(check, 100)
            .unwrap()
            .events
            .iter()
            .any(|line| words.iter().all(|word| line.note.contains(word)))
    }

    #[test]
    fn a_broken_bar_is_handed_in_as_a_fail_once_the_check_has_started() {
        let fail = format!("Read: 9 refusals in the 14:00 hour\nPass when: {BAR}\nResult: fail");
        // Its deployment is not recorded, so nothing has run to break the bar.
        let (store, _, task) = working("Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("production"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        active(&store, check);
        let unstarted = store
            .transition_task_with_note(check, TaskState::Review, &fail)
            .unwrap_err();
        assert!(
            matches!(&unstarted, TaskStoreError::InvalidCheck(said) if said.contains("has not started")),
            "{unstarted:?}"
        );

        // Started an hour ago and due in 23: a fail closes it now.
        let (store, worker, _, check) = started_check(3600);
        active(&store, check);
        store
            .transition_task_with_note(check, TaskState::Review, &fail)
            .unwrap();
        let closed = store.get_task(check).unwrap().check.unwrap();
        assert_eq!(closed.result, Some(swarm_domain::CheckResult::Fail));
        assert_eq!(closed.after_seconds, 24 * 3600, "the window stays as filed");
        let follow_up = store.get_task(closed.follow_up_task_id.unwrap()).unwrap();
        assert_eq!(follow_up.assigned_worker_id, Some(worker));
        assert!(
            handed_in_saying(&store, check, &["Handed in as a fail before", "ADR 0235"]),
            "the Check task says why it closed inside its window"
        );
    }

    #[test]
    fn an_early_pass_needs_the_operators_answer_on_a_card_on_the_check() {
        let (store, worker, _, check) = started_check(3600);
        active(&store, check);
        let pass = |early: &str| format!("{}\n{early}", pass_note());
        let refused = store
            .transition_task_with_note(check, TaskState::Review, &pass_note())
            .unwrap_err();
        assert!(
            matches!(&refused, TaskStoreError::InvalidCheck(said)
                if said.contains("not due for another 23 hours")
                    && said.contains("A fail can be handed in now")
                    && said.contains("Early: decision")),
            "the refusal says how to pass early: {refused:?}"
        );
        let unreadable = store
            .transition_task_with_note(check, TaskState::Review, &pass("Early: decision 0190f1d2"))
            .unwrap_err();
        assert!(
            matches!(&unreadable, TaskStoreError::InvalidCheck(said) if said.contains("no whole decision id")),
            "{unreadable:?}"
        );

        // A card nobody has answered, and an id that is no card, are not the
        // operator's answer.
        let card = card_on(&store, worker, check);
        for decision in [card.as_str(), "0190f1d2-3c4b-7a5e-8f60-112233445566"] {
            active(&store, check);
            let refused = store
                .transition_task_with_note(
                    check,
                    TaskState::Review,
                    &pass(&format!("Early: decision {decision}")),
                )
                .unwrap_err();
            assert!(
                matches!(&refused, TaskStoreError::InvalidCheck(said) if said.contains("is not the operator's resolved answer")),
                "{decision}: {refused:?}"
            );
            assert_eq!(store.get_task(check).unwrap().check.unwrap().result, None);
        }

        store
            .resolve_decision_request(card.parse().unwrap(), "Pass it now", "", "test")
            .unwrap();
        active(&store, check);
        store
            .transition_task_with_note(
                check,
                TaskState::Review,
                &pass(&format!("Early: decision {card}")),
            )
            .unwrap();
        let closed = store.get_task(check).unwrap().check.unwrap();
        assert_eq!(closed.result, Some(swarm_domain::CheckResult::Pass));
        assert!(
            handed_in_saying(
                &store,
                check,
                &["Handed in as a pass before", &card, "\"Pass it now\""]
            ),
            "the Check task names the card and the answer"
        );
    }

    #[test]
    fn a_failed_check_files_one_follow_up_for_the_same_worker() {
        let (store, worker, task, check) = started_check(25 * 3600);
        store.resume_cleared_waits(now(&store)).unwrap();
        store.transition_task(check, TaskState::Active).unwrap();
        let fail = format!("Read: 9 refusals in the 14:00 hour\nPass when: {BAR}\nResult: fail");
        store
            .transition_task_with_note(check, TaskState::Review, &fail)
            .unwrap();
        let carried = store.get_task(check).unwrap().check.unwrap();
        assert_eq!(carried.result, Some(swarm_domain::CheckResult::Fail));
        let follow_up = store.get_task(carried.follow_up_task_id.unwrap()).unwrap();
        assert_eq!(follow_up.state, TaskState::Ready);
        assert_eq!(follow_up.assigned_worker_id, Some(worker));
        assert!(
            follow_up
                .description
                .contains("9 refusals in the 14:00 hour")
        );
        assert!(follow_up.description.contains(&task.to_string()));
        assert_eq!(queued_briefings(&store, follow_up.id), 1);

        // Sent back and handed in again with a plain answer: the closed
        // check is not read again, and no second follow-up is filed.
        store.transition_task(check, TaskState::Active).unwrap();
        store
            .transition_task_with_note(
                check,
                TaskState::Review,
                "Answered: the reading came from the API log on the production host.",
            )
            .unwrap();
        let follow_ups: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE title LIKE 'Follow-up:%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(follow_ups, 1);
    }

    /// A check holds its task only until its time, and only while it is the
    /// task's own wait: a wait on the operator set on top of one is theirs,
    /// and a due check still blocked is held by nothing (ADR 0222).
    #[test]
    fn a_check_holds_its_task_only_until_its_time_and_under_its_own_wait() {
        let (store, _, _, check) = started_check(3600);
        let waiting = store.get_task(check).unwrap();
        assert!(waiting.check.as_ref().unwrap().holding);
        assert_eq!(waiting.lane, Some(BlockedLane::Scheduled));
        assert_eq!(waiting.next_move_owner, NextMoveOwner::Blocked);

        store.transition_task(check, TaskState::Active).unwrap();
        store
            .transition_task_with_note(
                check,
                TaskState::Blocked,
                "Waiting on: operator\nNeeds: turn the export back on so the count can be read",
            )
            .unwrap();
        let theirs = store.get_task(check).unwrap();
        assert!(
            theirs.check.as_ref().unwrap().holding,
            "still before its time"
        );
        assert_eq!(theirs.lane, Some(BlockedLane::WaitingOnOthers));
        assert_eq!(
            theirs.lane_through, None,
            "no task to name: it waits on them"
        );
        let listed = store
            .list_tasks()
            .unwrap()
            .into_iter()
            .find(|task| task.id == check)
            .unwrap();
        assert_eq!(
            listed.lane,
            Some(BlockedLane::WaitingOnOthers),
            "the board's listing too"
        );

        let (store, _, _, check) = started_check(25 * 3600);
        let due = store.get_task(check).unwrap();
        assert!(!due.check.as_ref().unwrap().holding);
        assert_eq!(
            due.next_move_owner,
            NextMoveOwner::Worker,
            "its date has come, so it is its worker's move"
        );
        // With no wait left to say whose move it is, only the hold decides,
        // and a due check no longer holds.
        store
            .connection()
            .unwrap()
            .execute(
                "DELETE FROM task_waits WHERE task_id = ?1",
                [check.to_string()],
            )
            .unwrap();
        assert_eq!(
            store.get_task(check).unwrap().next_move_owner,
            NextMoveOwner::Queen
        );
        let held: bool = store
            .connection()
            .unwrap()
            .query_row(
                concat!(
                    "SELECT ",
                    crate::task_waits::typed_wait_holds!("task", "unixepoch()"),
                    " FROM tasks task WHERE task.id = ?1"
                ),
                [check.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!held, "the alarms agree with the board");
    }

    #[test]
    fn a_check_task_holds_itself_to_its_time_without_a_source() {
        let (store, worker, _, check) = started_check(3600);
        store.transition_task(check, TaskState::Active).unwrap();
        let due = store
            .get_task(check)
            .unwrap()
            .check
            .unwrap()
            .due_at
            .unwrap();
        // Its Check line is its source (ADR 0223).
        store
            .transition_task_with_note_as(
                check,
                TaskState::Blocked,
                &format!(
                    "Blocked until: {}",
                    swarm_domain::format_rfc3339_seconds(due)
                ),
                &swarm_domain::TaskActivityActor::worker(worker),
            )
            .unwrap();
        assert_eq!(store.get_task(check).unwrap().state, TaskState::Blocked);

        // Once its time has come the check no longer holds it, so a date its
        // worker puts on it is the worker's own and needs a source
        // (ADR 0225).
        let (store, worker, _, check) = started_check(25 * 3600);
        store.resume_cleared_waits(now(&store)).unwrap();
        store.transition_task(check, TaskState::Active).unwrap();
        let later = swarm_domain::format_rfc3339_seconds(now(&store) + 2 * 86_400);
        let refused = store
            .transition_task_with_note_as(
                check,
                TaskState::Blocked,
                &format!("Blocked until: {later}"),
                &swarm_domain::TaskActivityActor::worker(worker),
            )
            .unwrap_err();
        assert!(
            matches!(refused, TaskStoreError::InvalidTaskWait(_)),
            "{refused:?}"
        );
        assert_eq!(store.get_task(check).unwrap().state, TaskState::Active);
    }

    #[test]
    fn an_open_check_holds_off_the_blocked_work_alarms() {
        let (store, _, task) = working("Stop the refusal storm");
        store
            .transition_task_with_note(task, TaskState::Review, &handoff("development"))
            .unwrap();
        let check = checks_on(&store, task)[0];
        let held: bool = store
            .connection()
            .unwrap()
            .query_row(
                concat!(
                    "SELECT ",
                    crate::task_waits::typed_wait_holds!("task", "unixepoch()"),
                    " FROM tasks task WHERE task.id = ?1"
                ),
                [check.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(held, "waiting for its deployment is not work nobody owns");
    }
}
